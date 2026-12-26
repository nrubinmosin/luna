//! Folders held open by handle, and what lies in them reached through that
//! handle rather than by a path: a check made on a folder and the write or
//! removal that follows it then concern the same folder, whatever a link,
//! a junction or a folder put in its place at the same path does meanwhile.
//! The native window's library save and account deletion go through it
//! (library/commands.rs `library_write_checked`, accounts.rs `remove_held`).
//!
//! A folder is named by its identity on its drive (`Dir::id`): the volume's
//! serial number and the 128-bit file id on Windows, the device and inode
//! elsewhere. A folder held on Windows is shared for reading and writing but
//! not deletion, so it is neither renamed nor deleted while it is held.
//!
//! Windows: names are opened and made with `NtCreateFile` relative to the
//! folder's handle (its `RootDirectory`), a reparse point at a name opened as
//! itself (`FILE_OPEN_REPARSE_POINT`) and refused, or removed as itself; files
//! are renamed relative to the folder's handle (`NtSetInformationFile`) and
//! deleted through their own. Unix: `openat` with `O_NOFOLLOW`, `mkdirat`,
//! `renameat` (`renameat2(RENAME_NOREPLACE)` on Linux, `renameatx_np`'s
//! `RENAME_EXCL` on macOS, `linkat` elsewhere, where nothing may be
//! replaced) and `unlinkat` on the descriptors; a removal never crosses into
//! another device (`st_dev`). On Linux it also checks mount IDs on open
//! directories, including bind mounts on the same device.

use std::fs::File;
use std::io;
use std::path::Path;

#[cfg(target_os = "linux")]
fn mount(file: &File) -> io::Result<u64> {
    use std::os::fd::AsRawFd;
    let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: the live descriptor identifies the directory and stat
    // points to writable memory for the result.
    if unsafe { libc::statx(file.as_raw_fd(), c"".as_ptr(), libc::AT_EMPTY_PATH, libc::STATX_MNT_ID, stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statx succeeded and initialized the output.
    let stat = unsafe { stat.assume_init() };
    if stat.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::other("mount identity unavailable"));
    }
    Ok(stat.stx_mnt_id)
}

/// For the access lists of a tree, each set on a handle of the thing itself
/// (secret.rs `acl::protect_tree`).
#[cfg(windows)]
pub(crate) use sys::{kind, open_itself, open_listed};

fn settings_temp(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|s| s.strip_prefix('.'))
        .and_then(|s| s.strip_suffix(".luna-tmp"))
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn stale_temp(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.modified()?.elapsed().is_ok_and(|age| age.as_secs() >= 300))
}

/// A folder held open.
pub struct Dir {
    file: File,
}

#[cfg(target_os = "linux")]
impl std::os::fd::AsFd for Dir {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.file.as_fd()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Directory,
    File,
    Link,
}

/// Whether a folder that is not there is made, and for whom.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Make {
    No,
    /// With the access the folder it is in hands down.
    Plain,
    /// For this user alone (`secret::make_own_dir`).
    Private,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAccess {
    Read,
    View,
    Move,
}

/// A link, a junction or another reparse point, where a plain folder or file
/// was asked for.
fn not_plain(name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("{name} is a link, a junction or not a plain entry — Luna leaves it alone"))
}

/// One name, as an entry of a folder: no separator, no `.` or `..`, no
/// stream suffix, no NUL. What every call here is handed, so none of them
/// walks further than the one folder.
fn one_name(name: &str) -> io::Result<()> {
    let bad = name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) || (cfg!(windows) && name.contains(':'));
    if bad {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{name:?} is not a plain name")));
    }
    Ok(())
}

impl Dir {
    /// The folder at `path`, a link or junction at it followed: for a folder
    /// the person chose (the library's, the accounts root), which may be a
    /// link of their choosing. What it leads to is held from here on.
    pub fn open_followed(path: &Path) -> io::Result<Dir> {
        let file = sys::open_path(path, true)?;
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Dir { file })
    }

    /// A chosen root can itself be a link. Check its volume through the
    /// same handle used to reach everything below it.
    #[cfg(windows)]
    pub(crate) fn open_local_root(path: &Path) -> io::Result<Dir> {
        use crate::desktop::volume::{local_drive, local_handle};
        Self::open_local_windows_root(path, local_drive, local_handle)
    }

    #[cfg(windows)]
    fn open_local_windows_root(
        path: &Path,
        local_drive: impl FnOnce(&Path) -> bool,
        local_handle: impl FnOnce(&File) -> io::Result<bool>,
    ) -> io::Result<Dir> {
        if !local_drive(path) {
            return Err(io::Error::other("the account settings editor needs a fixed local drive"));
        }
        let dir = Self::open_followed(path)?;
        if !local_handle(&dir.file)? {
            return Err(io::Error::other("the account settings editor needs a local volume"));
        }
        Ok(dir)
    }

    #[cfg(not(windows))]
    pub(crate) fn open_local_root(path: &Path) -> io::Result<Dir> {
        let dir = Self::open_followed(path)?;
        sys::viewer_volume(&dir.file)?;
        Ok(dir)
    }

    /// The handle, for the access lists of what is in the folder
    /// (secret.rs `acl::Tree`).
    #[cfg(windows)]
    pub(crate) fn handle(&self) -> &File {
        &self.file
    }

    #[cfg(windows)]
    pub(crate) fn local_opened_name(&self) -> io::Result<String> {
        crate::desktop::volume::local_opened_name(&self.file)
    }

    /// Renames the selected folder relative to this held parent.
    pub(crate) fn rename_child_dir(&self, from: &str, to: &str, id: &str) -> io::Result<()> {
        self.move_child_dir(from, self, to, id)
    }

    pub(crate) fn move_child_dir(&self, from: &str, target: &Dir, to: &str, id: &str) -> io::Result<()> {
        one_name(from)?;
        one_name(to)?;
        let child = Dir { file: sys::child_dir(&self.file, from, Make::No, true)? };
        sys::plain_dir(&child.file).map_err(|_| not_plain(from))?;
        if !self.same_device(&child)? || child.id()? != id {
            return Err(io::Error::other("the selected account folder has changed"));
        }
        #[cfg(not(unix))]
        let same_target = false;
        // A case-only rename on a case-insensitive Unix volume can name
        // the same entry twice.
        #[cfg(unix)]
        let same_target = target.read_child(to)?.is_some_and(|dest| child.same_directory(&dest));
        #[cfg(unix)]
        sys::check_dir_entry(&self.file, &child.file, from)?;
        self.rename(target, &child.file, from, to, same_target)
    }

    /// The folder at `path` itself: a link, a junction or any other reparse
    /// point there is refused, never followed.
    pub fn open_itself(path: &Path) -> io::Result<Dir> {
        let file = sys::open_path(path, false)?;
        sys::plain_dir(&file).map_err(|_| not_plain(&path.to_string_lossy()))?;
        Ok(Dir { file })
    }

    /// Starts an identity walk at a validated filesystem root.
    pub(crate) fn comparison_root(path: &Path) -> io::Result<Dir> {
        Self::walk_root(path, false)
    }

    pub(crate) fn viewer_root(path: &Path) -> io::Result<Dir> {
        Self::walk_root(path, true)
    }

    fn walk_root(path: &Path, viewing: bool) -> io::Result<Dir> {
        let file = sys::comparison_root(path, viewing)?;
        sys::plain_dir(&file).map_err(|_| not_plain(&path.to_string_lossy()))?;
        if viewing {
            sys::viewer_volume(&file)?;
        }
        Ok(Dir { file })
    }

    /// Opens a single normal path component with only the access needed to
    /// walk and compare directories. The caller supplies the component.
    pub(crate) fn comparison_child(&self, name: &str) -> io::Result<Dir> {
        self.walk_child(name, false)
    }

    pub(crate) fn viewer_child(&self, name: &str) -> io::Result<Dir> {
        one_name(name)?;
        self.walk_child(name, true)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn browser_child(&self, name: &str) -> io::Result<Dir> {
        if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\0']) {
            return Err(not_plain(name));
        }
        self.walk_child(name, true)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn create_directory(&self, name: &str) -> io::Result<()> {
        one_name(name)?;
        sys::create_directory(&self.file, name)
    }

    /// Enumerate the admitted Linux directory, not its former pathname.
    /// Cap the scan even when no entry makes it into the folder picker.
    #[cfg(target_os = "linux")]
    pub(crate) fn browser_children(&self, max_scan: usize) -> io::Result<Vec<String>> {
        use std::os::fd::AsRawFd;
        let mut names = Vec::new();
        for (index, entry) in std::fs::read_dir(format!("/proc/self/fd/{}", self.file.as_raw_fd()))?.enumerate() {
            if index == max_scan {
                return Err(io::Error::other("too many entries to browse; enter the folder path instead"));
            }
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                if let Some(name) =
                    entry.file_name().into_string().ok().filter(|name| name.len() <= 255 && !name.chars().any(char::is_control))
                {
                    names.push(name);
                }
            }
        }
        Ok(names)
    }

    fn walk_child(&self, name: &str, viewing: bool) -> io::Result<Dir> {
        let file = sys::comparison_child(&self.file, name, viewing)?;
        sys::plain_dir(&file).map_err(|_| not_plain(name))?;
        if viewing {
            sys::viewer_volume(&file)?;
        }
        Ok(Dir { file })
    }

    pub(crate) fn same_directory(&self, other: &Dir) -> bool {
        sys::same_directory(&self.file, &other.file)
    }

    #[cfg(windows)]
    pub(crate) fn final_path(&self) -> io::Result<String> {
        crate::desktop::volume::final_path(&self.file)
    }

    /// The folder's identity on its drive.
    pub fn id(&self) -> io::Result<String> {
        sys::id(&self.file)
    }

    pub(crate) fn file_id(file: &File) -> io::Result<String> {
        sys::id(file)
    }

    /// Open a single name as itself and keep it from being renamed or
    /// changed while host bind resolution checks its type or link target.
    #[cfg(windows)]
    pub(crate) fn host_path_component(parent: &File, name: &str, traverse: bool) -> io::Result<File> {
        one_name(name)?;
        sys::host_path_component(parent, name, traverse)
    }

    pub(crate) fn single_link(file: &File) -> io::Result<bool> {
        sys::single_link(file)
    }

    #[cfg(unix)]
    pub(crate) fn save_stage(&self, make: bool) -> io::Result<Option<Self>> {
        sys::save_stage(&self.file, make).map(|file| file.map(|file| Self { file }))
    }

    #[cfg(unix)]
    pub(crate) fn install_from(&self, stage: &Self, file: &File, from: &str, to: &str, replace: bool) -> io::Result<()> {
        one_name(from)?;
        sys::check_staged(&stage.file, file, from)?;
        stage.rename(self, file, from, to, replace)
    }

    #[cfg(unix)]
    pub(crate) fn sync(&self) -> io::Result<()> {
        self.file.sync_all()
    }

    #[cfg(unix)]
    pub(crate) fn remove_staged(&self, file: &File, name: &str) {
        sys::remove_staged(&self.file, file, name);
    }

    pub(crate) fn sweep_temps(&self, prefix: &str) -> io::Result<()> {
        sys::sweep_temps(&self.file, |name| settings_temp(name, prefix), false)
    }

    /// Like the settings sweep, but Linux core writers hold an exclusive
    /// file lock on Unix. On Windows the creating handle denies deletion.
    pub(crate) fn sweep_locked_temps(&self, matches_name: impl Fn(&str) -> bool) -> io::Result<()> {
        sys::sweep_temps(&self.file, matches_name, true)
    }

    /// Whether `other` lies on the same volume or device as this folder.
    pub fn same_device(&self, other: &Dir) -> io::Result<bool> {
        Ok(sys::device(&self.file)? == sys::device(&other.file)?)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn same_mount(&self, other: &Self) -> io::Result<bool> {
        Ok(mount(&self.file)? == mount(&other.file)?)
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn same_mount(&self, other: &Self) -> io::Result<bool> {
        self.same_device(other)
    }

    /// The folder `name` in this one, opened as itself (a link or any other
    /// reparse point there refused), made where `make` and it is not there;
    /// None where it is not there and not made.
    pub fn child_dir(&self, name: &str, make: bool) -> io::Result<Option<Dir>> {
        self.child(name, if make { Make::Plain } else { Make::No })
    }

    /// `child_dir`, for a folder of Luna's own in its data folder: one made here
    /// is private as it is made (`secret::own_dir`).
    pub fn own_child_dir(&self, name: &str) -> io::Result<Dir> {
        self.child(name, Make::Private)?.ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn child(&self, name: &str, make: Make) -> io::Result<Option<Dir>> {
        one_name(name)?;
        let file = match sys::child_dir(&self.file, name, make, false) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound && make == Make::No => return Ok(None),
            Err(e) => return Err(e),
        };
        sys::plain_dir(&file).map_err(|_| not_plain(name))?;
        Ok(Some(Dir { file }))
    }

    pub(crate) fn read_child(&self, name: &str) -> io::Result<Option<Dir>> {
        one_name(name)?;
        match sys::read_child(&self.file, name) {
            Ok(file) => {
                sys::plain_dir(&file).map_err(|_| not_plain(name))?;
                Ok(Some(Dir { file }))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn private_child(&self, name: &str, make: bool) -> io::Result<Option<Dir>> {
        one_name(name)?;
        let Some(file) = sys::private_child(&self.file, name, make)? else { return Ok(None) };
        let child = Dir { file };
        if !self.same_mount(&child)? {
            return Err(not_plain(name));
        }
        Ok(Some(child))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn modified(&self) -> io::Result<std::time::SystemTime> {
        self.file.metadata()?.modified()
    }

    pub(crate) fn entries(&self) -> io::Result<Vec<(String, EntryKind)>> {
        sys::entries(&self.file)
    }

    /// Only candidate names are checked, and a name gone since enumeration
    /// is absent. Other inspection errors still belong to the caller.
    #[cfg(target_os = "linux")]
    pub(crate) fn named_directories(&self, accepts: impl Fn(&str) -> bool) -> io::Result<Vec<String>> {
        sys::named_directories(&self.file, accepts)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn child_names(&self) -> io::Result<Vec<std::ffi::OsString>> {
        sys::child_names(&self.file)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn attachment_bytes(&self) -> io::Result<u64> {
        sys::attachment_bytes(&self.file)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn attachment_child(&self, name: &str) -> io::Result<Option<Dir>> {
        one_name(name)?;
        let Some(file) = sys::attachment_child(&self.file, name)? else { return Ok(None) };
        let dir = Dir { file };
        if !self.same_mount(&dir)? {
            return Err(not_plain(name));
        }
        Ok(Some(dir))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn remove_attachment_tree(&self, name: &str, id: &str) -> io::Result<bool> {
        let Some(dir) = self.attachment_child(name)? else { return Ok(false) };
        if dir.id()? != id {
            return Err(not_plain(name));
        }
        sys::restore_attachment_access(&dir.file)?;
        self.remove_tree(name, Some(id))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn create_private_directory(&self, name: &str) -> io::Result<()> {
        one_name(name)?;
        sys::create_directory_mode(&self.file, name, 0o700)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn publish_attachment_dir(&self, name: &str, child: &Dir, target: &Dir, dest: &str) -> io::Result<()> {
        one_name(name)?;
        if !self.same_mount(child)? || !self.same_mount(target)? {
            return Err(not_plain(name));
        }
        let current = self.private_child(name, false)?.ok_or(io::ErrorKind::NotFound)?;
        if !current.same_directory(child) {
            return Err(not_plain(name));
        }
        sys::check_dir_entry(&self.file, &child.file, name)?;
        self.rename(target, &child.file, name, dest, false)?;
        sys::check_dir_entry(&target.file, &child.file, dest)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn attachment_inode(&self) -> io::Result<u64> {
        use std::os::unix::fs::MetadataExt;
        Ok(self.file.metadata()?.ino())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn check_attachment_file(&self, name: &str, file: &File) -> io::Result<()> {
        one_name(name)?;
        sys::check_staged(&self.file, file, name)
    }

    /// The file `name` in this folder, opened as itself for reading and
    /// held by the handle's own word to a plain file (no link, no reparse
    /// point, no FIFO waited on); None where nothing is there.
    pub fn open_file(&self, name: &str) -> io::Result<Option<File>> {
        self.open_file_with(name, FileAccess::Read)
    }

    /// Like `open_file`, with the viewer's local-filesystem policy.
    pub(crate) fn viewer_file(&self, name: &str) -> io::Result<Option<File>> {
        self.open_file_with(name, FileAccess::View)
    }

    fn open_file_with(&self, name: &str, access: FileAccess) -> io::Result<Option<File>> {
        one_name(name)?;
        let file = match sys::open_file(&self.file, name, access) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            #[cfg(unix)]
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(not_plain(name)),
            Err(e) => return Err(e),
        };
        if !sys::plain_file(&file)? {
            return Err(not_plain(name));
        }
        if access == FileAccess::View {
            sys::viewer_volume(&file)?;
        }
        Ok(Some(file))
    }

    /// Delete one private journal file while the owning writer holds its lock.
    pub(crate) fn remove_single_file(&self, name: &str) -> io::Result<()> {
        if let Some(file) = self.open_file_with(name, FileAccess::Move)? {
            if !Self::single_link(&file)? {
                return Err(not_plain(name));
            }
            self.remove_file(&file, name);
        }
        Ok(())
    }

    pub(crate) fn move_file(&self, from: &str, target: &Dir, to: &str) -> io::Result<()> {
        let file = self.open_file_with(from, FileAccess::Move)?.ok_or(io::ErrorKind::NotFound)?;
        self.rename(target, &file, from, to, false)
    }

    /// A new file `name` in this folder, made there and nowhere else (one
    /// already at the name, a link included, is an error), open for writing:
    /// this user's alone from the moment it exists where `private`, else of
    /// the folder's access, as anything made there is.
    pub fn create_new(&self, name: &str, private: bool) -> io::Result<File> {
        one_name(name)?;
        sys::create_new(&self.file, name, private)
    }

    /// A sibling to replace an account's file, open to copy its DACL.
    #[cfg(windows)]
    pub fn create_account_temp(&self, name: &str) -> io::Result<File> {
        one_name(name)?;
        sys::create_new_with_access(&self.file, name, true, windows::Win32::Storage::FileSystem::WRITE_DAC.0)
    }

    /// Renames `file`, at `from` in this folder, onto `to` in `target`: in place of
    /// what is there where `replace` (that entry goes; nothing is written
    /// into what it named), else only while nothing is (`AlreadyExists`).
    pub fn rename(&self, target: &Self, file: &File, from: &str, to: &str, replace: bool) -> io::Result<()> {
        one_name(from)?;
        one_name(to)?;
        sys::rename(&self.file, &target.file, file, from, to, replace)
    }

    /// Takes away a file a write that failed left at `name`, best effort.
    pub fn remove_file(&self, file: &File, name: &str) {
        if one_name(name).is_ok() {
            sys::remove_file(&self.file, file, name);
        }
    }

    #[cfg(any(test, target_os = "linux"))]
    pub(crate) fn remove_empty_child(&self, name: &str, id: &str) -> io::Result<()> {
        one_name(name)?;
        let opened = sys::child_dir(&self.file, name, Make::No, true)?;
        sys::plain_dir(&opened)?;
        if sys::id(&opened)? != id || sys::device(&self.file)? != sys::device(&opened)? {
            return Err(not_plain(name));
        }
        sys::remove_empty_dir(&self.file, &opened, name)
    }

    #[cfg(any(test, target_os = "linux"))]
    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self { file: self.file.try_clone()? })
    }

    /// The folder `name` in this one and everything in it, removed as it is
    /// held: opened as itself (a link or any other reparse point there
    /// refused), held to `id` where one is given before anything goes, on
    /// this folder's device, and emptied through its handle, a link or
    /// junction inside removed as itself and never followed, a mount inside
    /// refused before anything goes. Ok(false): nothing was at the name.
    pub fn remove_tree(&self, name: &str, id: Option<&str>) -> io::Result<bool> {
        one_name(name)?;
        let dir = match sys::child_dir(&self.file, name, Make::No, true) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        sys::plain_dir(&dir).map_err(|_| not_plain(name))?;
        if let Some(id) = id {
            if sys::id(&dir)? != id {
                return Err(io::Error::other(format!("{name} is not the folder you were asked about: it was replaced")));
            }
        }
        let top = sys::device(&self.file)?;
        same_device(top, sys::device(&dir)?, name)?;
        sys::remove_tree(&self.file, dir, name, top)?;
        Ok(true)
    }
}

/// Refuses a folder on another device or volume than `top`: a mount inside a
/// tree being removed, whose files are not the tree's.
fn same_device(top: u64, here: u64, name: &str) -> io::Result<()> {
    if top != here {
        return Err(io::Error::other(format!("{name} is another drive mounted here — Luna removes nothing past it")));
    }
    Ok(())
}

#[cfg(windows)]
mod sys {
    use super::same_device;
    use std::fs::File;
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, RawHandle};
    use std::path::Path;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows::Wdk::Storage::FileSystem::{
        FileRenameInformation, NtCreateFile, NtSetInformationFile, FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
        FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_DISPOSITION,
        NTCREATEFILE_CREATE_OPTIONS,
    };
    use windows::Win32::Foundation::{
        LocalFree, RtlNtStatusToDosError, ERROR_NO_MORE_FILES, HANDLE, HLOCAL, OBJ_CASE_INSENSITIVE, UNICODE_STRING,
    };
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_DESCRIPTOR};
    use windows::Win32::Storage::FileSystem::{
        FileAttributeTagInfo, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx, FileFullDirectoryInfo,
        FileFullDirectoryRestartInfo, FileIdInfo, GetFileInformationByHandleEx, SetFileInformationByHandle, DELETE, FILE_ACCESS_RIGHTS,
        FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO,
        FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, FILE_WRITE_ATTRIBUTES, READ_CONTROL,
        SYNCHRONIZE,
    };
    use windows::Win32::System::IO::IO_STATUS_BLOCK;

    fn win(e: windows::core::Error) -> io::Error {
        io::Error::from_raw_os_error(e.code().0 & 0xFFFF)
    }

    /// A folder by path, shared for reading and writing but not deletion;
    /// as itself unless `follow`.
    pub fn open_path(path: &Path, follow: bool) -> io::Result<File> {
        let flags = FILE_FLAG_BACKUP_SEMANTICS.0 | if follow { 0 } else { FILE_FLAG_OPEN_REPARSE_POINT.0 };
        std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0).custom_flags(flags).open(path)
    }

    fn comparison_share(viewing: bool) -> FILE_SHARE_MODE {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        if viewing {
            share | FILE_SHARE_DELETE
        } else {
            share
        }
    }

    pub fn comparison_root(path: &Path, viewing: bool) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .access_mode(FILE_TRAVERSE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(comparison_share(viewing).0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
    }

    pub fn comparison_child(parent: &File, name: &str, viewing: bool) -> io::Result<File> {
        create(
            parent,
            &wide(name),
            FILE_TRAVERSE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
            comparison_share(viewing),
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
        )
    }

    pub fn host_path_component(parent: &File, name: &str, traverse: bool) -> io::Result<File> {
        let access = FILE_READ_ATTRIBUTES | SYNCHRONIZE | if traverse { FILE_TRAVERSE } else { FILE_ACCESS_RIGHTS(0) };
        create(parent, &wide(name), access.0, FILE_SHARE_READ, FILE_OPEN, FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT, None)
    }

    pub fn viewer_volume(file: &File) -> io::Result<()> {
        let resolved = crate::desktop::volume::final_path(file)?;
        if crate::desktop::volume::is_remote(&resolved) {
            return Err(io::Error::other("the file viewer needs a local volume"));
        }
        Ok(())
    }

    pub fn same_directory(a: &File, b: &File) -> bool {
        use crate::desktop::volume;
        match (volume::directory_stamp(a), volume::directory_stamp(b)) {
            (Some((_, Some(a))), Some((_, Some(b)))) => a == b,
            (Some((a, _)), Some((b, _))) => a == b,
            _ => false,
        }
    }

    fn tag_info(file: &File) -> io::Result<FILE_ATTRIBUTE_TAG_INFO> {
        let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: the File's handle, open through the call; the buffer is of the size passed.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileAttributeTagInfo,
                (&raw mut tag).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        }
        .map_err(win)?;
        Ok(tag)
    }

    fn attributes(file: &File) -> io::Result<u32> {
        Ok(tag_info(file)?.FileAttributes)
    }

    /// A folder and no reparse point of any kind, by the handle's word.
    pub fn plain_dir(file: &File) -> io::Result<()> {
        let a = attributes(file)?;
        if a & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || a & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
            return Err(io::Error::other("not a plain folder"));
        }
        Ok(())
    }

    pub fn plain_file(file: &File) -> io::Result<bool> {
        let a = attributes(file)?;
        Ok(a & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0) == 0)
    }

    pub fn single_link(file: &File) -> io::Result<bool> {
        use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the live file handle and an output record.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.map_err(win)?;
        Ok(info.nNumberOfLinks == 1)
    }

    fn id_info(file: &File) -> io::Result<FILE_ID_INFO> {
        let mut id = FILE_ID_INFO::default();
        // SAFETY: the File's handle, open through the call; the buffer is of
        // the size the call is told.
        unsafe {
            GetFileInformationByHandleEx(HANDLE(file.as_raw_handle()), FileIdInfo, (&raw mut id).cast(), size_of::<FILE_ID_INFO>() as u32)
        }
        .map_err(win)?;
        Ok(id)
    }

    pub fn id(file: &File) -> io::Result<String> {
        let id = id_info(file)?;
        let hex: String = id.FileId.Identifier.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("{:016x}:{hex}", id.VolumeSerialNumber))
    }

    pub fn device(file: &File) -> io::Result<u64> {
        Ok(id_info(file)?.VolumeSerialNumber)
    }

    /// What is at `name` in the folder `parent` is open on, whatever it is, as
    /// itself; with an empty name that folder once more. For a look at it
    /// and its access list alone, with just the `access` asked for: not even
    /// the `SYNCHRONIZE` every Win32 open adds, which an access list may keep
    /// from its own owner. So nothing is read or written through it, and it
    /// is in nobody's way: without a right to the content, what others have
    /// open there and how they share it does not matter.
    pub fn open_itself(parent: &File, name: &[u16], access: u32) -> io::Result<File> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        create(parent, name, access, share, FILE_OPEN, FILE_OPEN_REPARSE_POINT, None)
    }

    /// The names in the folder at `name` (as `open_itself` finds it), and the
    /// folder open to reach them by. Refused where a link is there. While it
    /// is open so with `pin`, nobody can rename, move or delete it, and one
    /// somebody is about to is refused (`ERROR_SHARING_VIOLATION`); without,
    /// what is reached is what it held, wherever it has gone meanwhile.
    pub fn open_listed(parent: &File, name: &[u16], pin: bool) -> io::Result<(File, Vec<Vec<u16>>)> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let dir = create(
            parent,
            name,
            FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
            if pin { share } else { share | FILE_SHARE_DELETE },
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
        )?;
        if kind(&dir)? != super::EntryKind::Directory {
            return Err(io::Error::other("a link or junction where a folder was"));
        }
        let names = list(&dir)?.into_iter().map(|(name, _)| name).collect();
        Ok((dir, names))
    }

    /// What `file` is open on, by its handle's word: a link where std counts
    /// it one, a reparse point that stands for another name (a symlink, a
    /// junction). Any other (a cloud file's placeholder) is the file or folder
    /// it is.
    pub fn kind(file: &File) -> io::Result<super::EntryKind> {
        use super::EntryKind;
        const NAME_SURROGATE: u32 = 0x2000_0000;
        let tag = tag_info(file)?;
        Ok(if tag.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && tag.ReparseTag & NAME_SURROGATE != 0 {
            EntryKind::Link
        } else if tag.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            EntryKind::Directory
        } else {
            EntryKind::File
        })
    }

    /// `name` in the folder `parent` is open on, opened or made by
    /// `disposition`; one it makes gets `sddl` (None: what the folder hands
    /// down). Matched without regard to case, as Win32 matches names.
    fn create(
        parent: &File,
        name: &[u16],
        access: u32,
        share: FILE_SHARE_MODE,
        disposition: NTCREATEFILE_CREATE_DISPOSITION,
        options: NTCREATEFILE_CREATE_OPTIONS,
        sddl: Option<&str>,
    ) -> io::Result<File> {
        let bytes = u16::try_from(name.len() * 2).map_err(|_| io::Error::other("a name too long"))?;
        let object = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(name.as_ptr().cast_mut()) };
        let mut sd = PSECURITY_DESCRIPTOR::default();
        if let Some(sddl) = sddl {
            let text: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
            // SAFETY: a NUL-terminated string; the descriptor made is freed below.
            unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(text.as_ptr()), SDDL_REVISION_1, &mut sd, None) }
                .map_err(win)?;
        }
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: HANDLE(parent.as_raw_handle()),
            ObjectName: &object,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: sd.0 as *const SECURITY_DESCRIPTOR,
            SecurityQualityOfService: std::ptr::null(),
        };
        let mut handle = HANDLE::default();
        let mut status_block = IO_STATUS_BLOCK::default();
        // SAFETY: `object`, the name it points at and the descriptor outlive
        // the call; the handle returned is owned by the File made of it.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                FILE_ACCESS_RIGHTS(access),
                &attributes,
                &mut status_block,
                None,
                FILE_ATTRIBUTE_NORMAL,
                share,
                disposition,
                options,
                None,
                0,
            )
        };
        if !sd.0.is_null() {
            // SAFETY: the descriptor made above, freed once.
            let _ = unsafe { LocalFree(Some(HLOCAL(sd.0))) };
        }
        if status.0 < 0 {
            // SAFETY: a plain conversion of a status code.
            return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
        }
        // SAFETY: a handle just opened, owned by nothing else.
        Ok(unsafe { File::from_raw_handle(handle.0 as RawHandle) })
    }

    fn wide(name: &str) -> Vec<u16> {
        name.encode_utf16().collect()
    }

    const DIR_ACCESS: u32 = FILE_LIST_DIRECTORY.0
        | FILE_TRAVERSE.0
        | FILE_ADD_FILE.0
        | FILE_ADD_SUBDIRECTORY.0
        | FILE_READ_ATTRIBUTES.0
        | READ_CONTROL.0
        | SYNCHRONIZE.0;

    /// A folder in `parent`, as itself; with `DELETE` where `delete`, to be
    /// removed through the handle.
    pub fn child_dir(parent: &File, name: &str, make: super::Make, delete: bool) -> io::Result<File> {
        let access = DIR_ACCESS | if delete { DELETE.0 | FILE_WRITE_ATTRIBUTES.0 } else { 0 };
        let disposition = if make == super::Make::No { FILE_OPEN } else { FILE_OPEN_IF };
        // One that is there keeps the access it has.
        let sddl = match make {
            super::Make::Private => Some(crate::secret::private_sddl(&crate::secret::acl::user_sid()?)),
            super::Make::No | super::Make::Plain => None,
        };
        create(
            parent,
            &wide(name),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            disposition,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            sddl.as_deref(),
        )
    }

    pub fn read_child(parent: &File, name: &str) -> io::Result<File> {
        create(
            parent,
            &wide(name),
            FILE_LIST_DIRECTORY.0 | FILE_TRAVERSE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
        )
    }

    pub fn open_file(parent: &File, name: &str, access: super::FileAccess) -> io::Result<File> {
        create(
            parent,
            &wide(name),
            FILE_GENERIC_READ.0 | if access == super::FileAccess::Move { DELETE.0 } else { 0 },
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
        )
    }

    pub fn create_new(parent: &File, name: &str, private: bool) -> io::Result<File> {
        create_new_with_access(parent, name, private, 0)
    }

    pub(super) fn create_new_with_access(parent: &File, name: &str, private: bool, access: u32) -> io::Result<File> {
        let sddl = if private {
            let user = crate::secret::acl::user_sid()?;
            Some(format!("D:P(A;;FA;;;{user})(A;;FA;;;SY)(A;;FA;;;BA)"))
        } else {
            None
        };
        create(
            parent,
            &wide(name),
            FILE_GENERIC_WRITE.0 | FILE_GENERIC_READ.0 | DELETE.0 | access,
            FILE_SHARE_READ,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            sddl.as_deref(),
        )
    }

    /// `NtSetInformationFile`'s rename, as Win32's `SetFileInformationByHandle`
    /// refuses one relative to a folder's handle.
    pub fn rename(_source: &File, dir: &File, file: &File, _from: &str, to: &str, replace: bool) -> io::Result<()> {
        let name = wide(to);
        // The struct and the name's bytes after it, as Microsoft documents
        // the length: more than the name needs past `FileName`, which leaves
        // room for its NUL.
        let size = size_of::<FILE_RENAME_INFORMATION>() + name.len() * 2;
        // u64s, for the struct's alignment.
        let mut buf = vec![0u64; size.div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        let mut status_block = IO_STATUS_BLOCK::default();
        // SAFETY: the buffer holds the struct and the name after it, NUL
        // included, and is aligned for it; both handles are open through
        // the call.
        let status = unsafe {
            (*info).Anonymous.ReplaceIfExists = replace;
            (*info).RootDirectory = HANDLE(dir.as_raw_handle());
            (*info).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(name.as_ptr(), (&raw mut (*info).FileName).cast::<u16>(), name.len());
            NtSetInformationFile(HANDLE(file.as_raw_handle()), &mut status_block, info.cast(), size as u32, FileRenameInformation)
        };
        if status.0 < 0 {
            // SAFETY: a plain conversion of a status code.
            return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
        }
        Ok(())
    }

    pub fn remove_file(_dir: &File, file: &File, _name: &str) {
        let _ = delete(file);
    }

    /// Deletes what `file` is open on (opened with `DELETE`): at once and
    /// read-only or not where the file system takes POSIX semantics, else
    /// once its last handle closes, read-only taken off first.
    fn delete(file: &File) -> io::Result<()> {
        let handle = HANDLE(file.as_raw_handle());
        let ex = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
                FILE_DISPOSITION_FLAG_DELETE.0
                    | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
            ),
        };
        // SAFETY: the File's handle, open through the call; the struct is the call's.
        let posix = unsafe {
            SetFileInformationByHandle(handle, FileDispositionInfoEx, (&raw const ex).cast(), size_of::<FILE_DISPOSITION_INFO_EX>() as u32)
        };
        if posix.is_ok() {
            return Ok(());
        }
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: as above.
        unsafe { GetFileInformationByHandleEx(handle, FileBasicInfo, (&raw mut basic).cast(), size_of::<FILE_BASIC_INFO>() as u32) }
            .map_err(win)?;
        if basic.FileAttributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
            let left = basic.FileAttributes & !FILE_ATTRIBUTE_READONLY.0;
            basic.FileAttributes = if left == 0 { FILE_ATTRIBUTE_NORMAL.0 } else { left };
            // SAFETY: as above.
            unsafe { SetFileInformationByHandle(handle, FileBasicInfo, (&raw const basic).cast(), size_of::<FILE_BASIC_INFO>() as u32) }
                .map_err(win)?;
        }
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: as above.
        unsafe {
            SetFileInformationByHandle(handle, FileDispositionInfo, (&raw const info).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32)
        }
        .map_err(win)
    }

    /// The names in the folder `dir` is open on, `.` and `..` aside, with
    /// their attributes.
    fn list(dir: &File) -> io::Result<Vec<(Vec<u16>, u32)>> {
        let mut out = Vec::new();
        let mut buf = vec![0u64; 8 * 1024];
        let mut class = FileFullDirectoryRestartInfo;
        loop {
            // SAFETY: the File's handle, open through the call; the buffer is
            // of the size passed.
            let got = unsafe {
                GetFileInformationByHandleEx(HANDLE(dir.as_raw_handle()), class, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32)
            };
            if let Err(e) = got {
                if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                    return Ok(out);
                }
                return Err(win(e));
            }
            class = FileFullDirectoryInfo;
            let base = buf.as_ptr().cast::<u8>();
            let mut at = 0usize;
            loop {
                // SAFETY: the call wrote whole entries into the buffer, each
                // at an offset the one before names and aligned to 8; the
                // name lies within the entry.
                let (next, attrs, name) = unsafe {
                    let entry = base.add(at).cast::<FILE_FULL_DIR_INFO>();
                    let len = (*entry).FileNameLength as usize / 2;
                    let name = std::slice::from_raw_parts((&raw const (*entry).FileName).cast::<u16>(), len).to_vec();
                    ((*entry).NextEntryOffset as usize, (*entry).FileAttributes, name)
                };
                let dots = name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16];
                if !dots {
                    out.push((name, attrs));
                }
                if next == 0 {
                    break;
                }
                at += next;
            }
        }
    }

    pub fn entries(dir: &File) -> io::Result<Vec<(String, super::EntryKind)>> {
        use super::EntryKind;
        list(dir)?
            .into_iter()
            .map(|(name, attrs)| {
                let name = String::from_utf16(&name).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                let kind = if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                    EntryKind::Link
                } else if attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                Ok((name, kind))
            })
            .collect()
    }

    pub fn sweep_temps(dir: &File, matches_name: impl Fn(&str) -> bool, _locked: bool) -> io::Result<()> {
        for (wide, _) in list(dir)? {
            let Ok(name) = String::from_utf16(&wide) else { continue };
            if !matches_name(&name) {
                continue;
            }
            let Ok(file) = create(
                dir,
                &wide,
                FILE_GENERIC_READ.0 | DELETE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                None,
            ) else {
                continue;
            };
            if plain_file(&file)? && single_link(&file)? && super::stale_temp(&file)? {
                let _ = delete(&file);
            }
        }
        Ok(())
    }

    /// Empties the folder `dir` is open on (opened with `DELETE`) through
    /// its handle and deletes it. A reparse point inside is opened and
    /// deleted as itself, never followed; a mount point is one. `parent` and
    /// `name` are Unix's.
    pub fn remove_tree(_parent: &File, dir: File, _name: &str, top: u64) -> io::Result<()> {
        empty(&dir, top)?;
        delete(&dir)
    }

    #[cfg(test)]
    pub fn remove_empty_dir(_parent: &File, dir: &File, _name: &str) -> io::Result<()> {
        delete(dir)
    }

    fn empty(dir: &File, top: u64) -> io::Result<()> {
        for (name, attrs) in list(dir)? {
            let shown = String::from_utf16_lossy(&name);
            let child = create(
                dir,
                &name,
                DELETE.0 | FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0 | FILE_WRITE_ATTRIBUTES.0 | SYNCHRONIZE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                None,
            )
            .map_err(|e| io::Error::new(e.kind(), format!("{shown}: {e}")))?;
            // The handle's word, not the listing's: what is at the name now.
            let now = attributes(&child).unwrap_or(attrs);
            if now & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && now & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                same_device(top, device(&child)?, &shown)?;
                empty(&child, top)?;
            }
            delete(&child).map_err(|e| io::Error::new(e.kind(), format!("{shown}: {e}")))?;
        }
        Ok(())
    }
}

#[cfg(unix)]
mod sys {
    use super::same_device;
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
    use std::path::Path;

    fn c(name: &str) -> io::Result<CString> {
        CString::new(name).map_err(io::Error::other)
    }

    fn last<T>(r: libc::c_int, ok: T) -> io::Result<T> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(ok)
        }
    }

    fn own(fd: RawFd) -> io::Result<File> {
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a descriptor just opened, owned by nothing else.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn open_path(path: &Path, follow: bool) -> io::Result<File> {
        let flags = libc::O_DIRECTORY | libc::O_CLOEXEC | if follow { 0 } else { libc::O_NOFOLLOW };
        std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path)
    }

    #[cfg(target_os = "linux")]
    const COMPARISON_ACCESS: libc::c_int = libc::O_PATH;
    #[cfg(not(target_os = "linux"))]
    const COMPARISON_ACCESS: libc::c_int = libc::O_RDONLY;
    const COMPARISON_FLAGS: libc::c_int = COMPARISON_ACCESS | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    pub fn comparison_root(path: &Path, _viewing: bool) -> io::Result<File> {
        std::fs::OpenOptions::new().read(true).custom_flags(COMPARISON_FLAGS).open(path)
    }

    pub fn comparison_child(parent: &File, name: &str, _viewing: bool) -> io::Result<File> {
        let name = c(name)?;
        // SAFETY: the held folder's descriptor and a NUL-terminated name.
        own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), COMPARISON_FLAGS) })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn viewer_local_type(kind: libc::c_long) -> bool {
        // Linux's magic.h. FUSE includes network clients such as SSHFS.
        const REFUSED: &[u32] = &[
            0x0187,
            0x9fa0,
            0x6265_6572, // autofs, proc, sysfs
            0x5346_414f,
            0x6b41_4653,
            0x6969,
            0x564c, // AFS, NFS, NCP
            0x517b,
            0xff53_4d42,
            0xfe53_4d42, // SMB, CIFS, SMB2
            0x00c3_6400,
            0x7375_7245,
            0x0102_1997,
            0x6573_5546, // Ceph, Coda, 9P, FUSE
        ];
        !REFUSED.contains(&(kind as u32))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn viewer_volume(file: &File) -> io::Result<()> {
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: an open descriptor and a writable statfs buffer.
        last(unsafe { libc::fstatfs(file.as_raw_fd(), info.as_mut_ptr()) }, ())?;
        // SAFETY: fstatfs succeeded and initialized the buffer.
        let info = unsafe { info.assume_init() };
        #[cfg(target_os = "linux")]
        let local = viewer_local_type(info.f_type);
        #[cfg(target_os = "macos")]
        let local = {
            let fs = info.f_fstypename.iter().map(|&ch| ch as u8).take_while(|&ch| ch != 0);
            info.f_flags & (libc::MNT_LOCAL as u32 | libc::MNT_AUTOMOUNTED as u32) == libc::MNT_LOCAL as u32
                && !fs.eq(b"autofs".iter().copied())
        };
        if !local {
            return Err(io::Error::other("a local, non-automounted filesystem is required"));
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn viewer_volume(_: &File) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "cannot verify a local filesystem"))
    }

    pub fn same_directory(a: &File, b: &File) -> bool {
        matches!((a.metadata(), b.metadata()), (Ok(a), Ok(b)) if a.dev() == b.dev() && a.ino() == b.ino())
    }

    pub fn plain_dir(file: &File) -> io::Result<()> {
        if !file.metadata()?.is_dir() {
            return Err(io::Error::other("not a plain folder"));
        }
        Ok(())
    }

    pub fn plain_file(file: &File) -> io::Result<bool> {
        Ok(file.metadata()?.is_file())
    }

    pub fn single_link(file: &File) -> io::Result<bool> {
        Ok(file.metadata()?.nlink() == 1)
    }

    pub fn id(file: &File) -> io::Result<String> {
        let m = file.metadata()?;
        Ok(format!("{:x}:{:x}", m.dev(), m.ino()))
    }

    pub fn device(file: &File) -> io::Result<u64> {
        Ok(file.metadata()?.dev())
    }

    fn open_dir_at(parent: &File, name: &CStr) -> io::Result<File> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: the held folder's descriptor and a NUL-terminated name.
        own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn create_directory(parent: &File, name: &str) -> io::Result<()> {
        create_directory_mode(parent, name, 0o777)
    }

    pub(super) fn create_directory_mode(parent: &File, name: &str, mode: libc::mode_t) -> io::Result<()> {
        let name = c(name)?;
        // SAFETY: the held directory's descriptor and a NUL-terminated component.
        last(unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), mode) }, ())
    }

    pub fn child_dir(parent: &File, name: &str, make: super::Make, _delete: bool) -> io::Result<File> {
        let name = c(name)?;
        let mode = match make {
            super::Make::No => None,
            super::Make::Plain => Some(0o777),
            super::Make::Private => Some(0o700),
        };
        if let Some(mode) = mode {
            // SAFETY: as above.
            if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), mode) } != 0 {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
        open_dir_at(parent, &name)
    }

    pub fn read_child(parent: &File, name: &str) -> io::Result<File> {
        open_dir_at(parent, &c(name)?)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn private_child(parent: &File, name: &str, make: bool) -> io::Result<Option<File>> {
        let name = c(name)?;
        // SAFETY: the live directory descriptor and a checked single name.
        if make && unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
        let dir = match open_dir_at(parent, &name) {
            Ok(dir) => dir,
            Err(error) if !make && error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let m = dir.metadata()?;
        // SAFETY: geteuid has no preconditions.
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || crate::secret::has_unix_acl(&dir)? {
            return Err(io::Error::other("The attachment directory is not private"));
        }
        Ok(Some(dir))
    }

    pub fn open_file(parent: &File, name: &str, access: super::FileAccess) -> io::Result<File> {
        let name = c(name)?;
        #[cfg(target_os = "linux")]
        if access == super::FileAccess::View {
            // O_PATH checks the leaf without activating an automount or
            // opening a device. Reopen the same inode through our descriptor.
            let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: the held directory and NUL-terminated name.
            let leaf = own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) })?;
            if !plain_file(&leaf)? {
                return Err(super::not_plain(&name.to_string_lossy()));
            }
            viewer_volume(&leaf)?;
            return File::open(format!("/proc/self/fd/{}", leaf.as_raw_fd()));
        }
        #[cfg(not(target_os = "linux"))]
        if access == super::FileAccess::View {
            // Avoid opening a visible special file for the viewer. The
            // no-follow open and subsequent handle check still guard a swap.
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: the held directory, NUL-terminated name, and writable stat buffer.
            if unsafe { libc::fstatat(parent.as_raw_fd(), name.as_ptr(), &raw mut stat, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
                return Err(io::Error::last_os_error());
            }
            if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Err(super::not_plain(&name.to_string_lossy()));
            }
        }
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: the held folder's descriptor and a NUL-terminated name.
        own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) })
    }

    pub fn create_new(parent: &File, name: &str, private: bool) -> io::Result<File> {
        let name = c(name)?;
        let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let mode: libc::c_uint = if private { 0o600 } else { 0o666 };
        // SAFETY: as above.
        own(unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, mode) })
    }

    pub fn save_stage(parent: &File, make: bool) -> io::Result<Option<File>> {
        let name = c".luna-settings-stage";
        // SAFETY: the live parent descriptor and a fixed single name.
        if make && unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
        let dir = match open_dir_at(parent, name) {
            Ok(dir) => dir,
            Err(error) if !make && error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let m = dir.metadata()?;
        // SAFETY: geteuid has no preconditions.
        if m.uid() != unsafe { libc::geteuid() }
            || m.mode() & 0o077 != 0
            || m.dev() != parent.metadata()?.dev()
            || crate::secret::has_unix_acl(&dir)?
        {
            return Err(io::Error::other("The settings staging directory is not private"));
        }
        Ok(Some(dir))
    }

    #[allow(clippy::unnecessary_cast)] // dev_t and ino_t vary by Unix.
    fn same_entry(dir: &File, name: &CStr, file: &File) -> io::Result<bool> {
        let st = lstat_at(dir, name)?;
        let m = file.metadata()?;
        Ok(st.st_dev as u64 == m.dev() && st.st_ino as u64 == m.ino() && m.nlink() == 1)
    }

    #[allow(clippy::unnecessary_cast)] // dev_t and ino_t vary by Unix.
    pub fn check_dir_entry(dir: &File, file: &File, name: &str) -> io::Result<()> {
        let st = lstat_at(dir, &c(name)?)?;
        let m = file.metadata()?;
        if st.st_dev as u64 != m.dev() || st.st_ino as u64 != m.ino() {
            return Err(io::Error::other("the selected account folder has changed"));
        }
        Ok(())
    }

    pub fn check_staged(stage: &File, file: &File, from: &str) -> io::Result<()> {
        // Unix renames names, not file descriptors. Within a held 0700
        // directory other users cannot exchange the verified source entry.
        if !same_entry(stage, &c(from)?, file)? {
            return Err(io::Error::other("The staged settings file was replaced"));
        }
        Ok(())
    }

    pub fn rename(source: &File, target: &File, _file: &File, from: &str, to: &str, replace: bool) -> io::Result<()> {
        let (from, to) = (c(from)?, c(to)?);
        let (src, dst) = (source.as_raw_fd(), target.as_raw_fd());
        if replace {
            // SAFETY: both held folder descriptors and NUL-terminated names.
            return last(unsafe { libc::renameat(src, from.as_ptr(), dst, to.as_ptr()) }, ());
        }
        #[cfg(target_os = "linux")]
        {
            // SAFETY: as above.
            let r = unsafe { libc::renameat2(src, from.as_ptr(), dst, to.as_ptr(), libc::RENAME_NOREPLACE) };
            match last(r, ()) {
                // A file system without it: a link and an unlink do the same.
                Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) => {}
                other => return other,
            }
        }
        #[cfg(target_os = "macos")]
        {
            // SAFETY: as above.
            let r = unsafe { libc::renameatx_np(src, from.as_ptr(), dst, to.as_ptr(), libc::RENAME_EXCL) };
            match last(r, ()) {
                Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => {}
                other => return other,
            }
        }
        // SAFETY: as above.
        last(unsafe { libc::linkat(src, from.as_ptr(), dst, to.as_ptr(), 0) }, ())?;
        // SAFETY: as above.
        unsafe { libc::unlinkat(src, from.as_ptr(), 0) };
        Ok(())
    }

    pub fn remove_file(dir: &File, _file: &File, name: &str) {
        if let Ok(name) = c(name) {
            // SAFETY: the held folder's descriptor and a NUL-terminated name.
            unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) };
        }
    }

    pub fn sweep_temps(dir: &File, matches_name: impl Fn(&str) -> bool, locked: bool) -> io::Result<()> {
        for name in list(dir)? {
            let Ok(text) = name.to_str() else { continue };
            if !matches_name(text) {
                continue;
            }
            let Ok(file) = open_file(dir, text, super::FileAccess::Read) else { continue };
            if plain_file(&file)? && (!locked || (single_link(&file)? && file.try_lock().is_ok())) && super::stale_temp(&file)? {
                remove_staged(dir, &file, text);
            }
        }
        Ok(())
    }

    pub fn remove_staged(dir: &File, file: &File, name: &str) {
        if c(name).is_ok_and(|entry| same_entry(dir, &entry, file).unwrap_or(false)) {
            remove_file(dir, file, name);
        }
    }

    /// The names in the folder `dir` is open on, `.` and `..` aside.
    fn list(dir: &File) -> io::Result<Vec<CString>> {
        // SAFETY: dup of a descriptor open through the call; fdopendir owns
        // the copy, closedir closes it.
        let copy = unsafe { libc::dup(dir.as_raw_fd()) };
        if copy < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a descriptor of a folder, handed over.
        let stream = unsafe { libc::fdopendir(copy) };
        if stream.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: the copy, not taken by fdopendir.
            unsafe { libc::close(copy) };
            return Err(e);
        }
        // From the start, whatever an earlier read of the descriptor left.
        // SAFETY: the stream just opened.
        unsafe { libc::rewinddir(stream) };
        let mut out = Vec::new();
        loop {
            #[cfg(target_os = "linux")]
            // SAFETY: this thread's errno, read below only after readdir returns null.
            unsafe {
                *libc::__errno_location() = 0;
            }
            #[cfg(target_os = "macos")]
            // SAFETY: as above.
            unsafe {
                *libc::__error() = 0;
            }
            // SAFETY: the stream is open; the entry is read before the next call.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(0) {
                        // SAFETY: the stream, closed once.
                        unsafe { libc::closedir(stream) };
                        return Err(error);
                    }
                }
                break;
            }
            // SAFETY: d_name is NUL-terminated within the entry.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name.to_bytes() != b"." && name.to_bytes() != b".." {
                out.push(name.to_owned());
            }
        }
        // SAFETY: the stream, closed once.
        unsafe { libc::closedir(stream) };
        Ok(out)
    }

    fn lstat_at(dir: &File, name: &CStr) -> io::Result<libc::stat> {
        // SAFETY: zeroed is a valid stat to be written over.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: the held folder's descriptor, a NUL-terminated name, a stat to fill.
        last(unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) }, st)
    }

    fn shown(name: &CStr) -> String {
        std::ffi::OsStr::from_bytes(name.to_bytes()).to_string_lossy().into_owned()
    }

    pub fn entries(dir: &File) -> io::Result<Vec<(String, super::EntryKind)>> {
        use super::EntryKind;
        list(dir)?
            .into_iter()
            .map(|name| {
                let kind = match lstat_at(dir, &name)?.st_mode & libc::S_IFMT {
                    libc::S_IFDIR => EntryKind::Directory,
                    libc::S_IFLNK => EntryKind::Link,
                    _ => EntryKind::File,
                };
                let name = name.into_string().map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                Ok((name, kind))
            })
            .collect()
    }

    #[cfg(target_os = "linux")]
    pub fn named_directories(dir: &File, accepts: impl Fn(&str) -> bool) -> io::Result<Vec<String>> {
        let mut out = Vec::new();
        for name in list(dir)? {
            let Ok(text) = name.to_str() else { continue };
            if !accepts(text) {
                continue;
            }
            match lstat_at(dir, &name) {
                Ok(st) if st.st_mode & libc::S_IFMT == libc::S_IFDIR => out.push(text.to_owned()),
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn child_names(dir: &File) -> io::Result<Vec<std::ffi::OsString>> {
        use std::os::unix::ffi::OsStringExt;
        let dir = File::open(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
        Ok(list(&dir)?.into_iter().map(|name| std::ffi::OsString::from_vec(name.into_bytes())).collect())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attachment_bytes(dir: &File) -> io::Result<u64> {
        let dir = File::open(format!("/proc/self/fd/{}", dir.as_raw_fd()))?;
        attachment_bytes_here(&dir)
    }

    #[cfg(target_os = "linux")]
    fn attachment_bytes_here(dir: &File) -> io::Result<u64> {
        let mut bytes = 0u64;
        for name in list(dir)? {
            let st = lstat_at(dir, &name)?;
            match st.st_mode & libc::S_IFMT {
                libc::S_IFREG => bytes = bytes.saturating_add(st.st_size.max(0) as u64),
                libc::S_IFDIR => {
                    let child = open_dir_at(dir, &name)?;
                    check_mount(dir, &child, "")?;
                    bytes = bytes.saturating_add(attachment_bytes_here(&child)?);
                }
                _ => {}
            }
        }
        Ok(bytes)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn attachment_child(dir: &File, name: &str) -> io::Result<Option<File>> {
        let name = c(name)?;
        match attachment_dir_at(dir, &name) {
            Ok(dir) => Ok(Some(dir)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    #[cfg(target_os = "linux")]
    fn attachment_dir_at(dir: &File, name: &CStr) -> io::Result<File> {
        // SAFETY: the live directory and NUL-terminated name. O_PATH can
        // hold a directory whose mode the agent made unreadable.
        own(unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn restore_attachment_access(dir: &File) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let proc = format!("/proc/self/fd/{}", dir.as_raw_fd());
        let mode = dir.metadata()?.mode();
        if mode & 0o700 != 0o700 {
            std::fs::set_permissions(&proc, std::fs::Permissions::from_mode(mode | 0o700))?;
        }
        let read = File::open(proc)?;
        for name in list(&read)? {
            if lstat_at(&read, &name)?.st_mode & libc::S_IFMT == libc::S_IFDIR {
                let child = attachment_dir_at(&read, &name)?;
                check_mount(&read, &child, "")?;
                restore_attachment_access(&child)?;
            }
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn check_mount(parent: &File, child: &File, name: &str) -> io::Result<()> {
        same_device(super::mount(parent)?, super::mount(child)?, name)
    }

    /// Walks the tree `dir` is open on and removes each entry where `remove`.
    // `dev_t` and `ino_t` are u64 on Linux, narrower elsewhere.
    #[allow(clippy::unnecessary_cast)]
    fn walk(dir: &File, top: u64, remove: bool) -> io::Result<()> {
        for name in list(dir)? {
            let st = lstat_at(dir, &name)?;
            if st.st_mode & libc::S_IFMT == libc::S_IFDIR {
                same_device(top, st.st_dev as u64, &shown(&name))?;
                let child = open_dir_at(dir, &name)?;
                #[cfg(target_os = "linux")]
                check_mount(dir, &child, &shown(&name))?;
                // What was opened is what was looked at.
                let m = child.metadata()?;
                if m.dev() != st.st_dev as u64 || m.ino() != st.st_ino as u64 {
                    return Err(io::Error::other(format!("{} changed while it was removed", shown(&name))));
                }
                walk(&child, top, remove)?;
                drop(child);
                if remove {
                    // SAFETY: the held folder's descriptor and a NUL-terminated name.
                    last(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }, ())
                        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", shown(&name))))?;
                }
            } else if remove {
                // A file, a link (removed as itself), a FIFO or a socket.
                // SAFETY: as above.
                last(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) }, ())
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", shown(&name))))?;
            }
        }
        Ok(())
    }

    /// Looks the whole tree over first (a mount anywhere in it refuses the
    /// removal before anything goes), then empties it through its handle and
    /// removes it from `parent`. Between the last look and that `unlinkat`
    /// another empty folder could be put at the name; that one goes then, and
    /// the one emptied stays, empty.
    #[allow(clippy::unnecessary_cast)]
    pub fn remove_tree(parent: &File, dir: File, name: &str, top: u64) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        check_mount(parent, &dir, name)?;
        walk(&dir, top, false)?;
        walk(&dir, top, true)?;
        let held = dir.metadata()?;
        drop(dir);
        let name = c(name)?;
        let st = lstat_at(parent, &name)?;
        if st.st_dev as u64 != held.dev() || st.st_ino as u64 != held.ino() {
            return Err(io::Error::other(format!("{} was replaced while it was removed; its contents went", shown(&name))));
        }
        // SAFETY: the held folder's descriptor and a NUL-terminated name.
        last(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }, ())
    }

    #[cfg(any(test, target_os = "linux"))]
    pub fn remove_empty_dir(parent: &File, dir: &File, name: &str) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        check_mount(parent, dir, name)?;
        check_dir_entry(parent, dir, name)?;
        let name = c(name)?;
        // SAFETY: parent is held and name is NUL-terminated. AT_REMOVEDIR cannot remove files or a nonempty directory.
        last(unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }, ())
    }
}

#[cfg(not(any(windows, unix)))]
mod sys {
    use std::fs::File;
    use std::io;
    use std::path::Path;

    fn none<T>() -> io::Result<T> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "no folder held by handle on this system"))
    }
    pub fn open_path(_: &Path, _: bool) -> io::Result<File> {
        none()
    }
    pub fn comparison_root(_: &Path, _: bool) -> io::Result<File> {
        none()
    }
    pub fn comparison_child(_: &File, _: &str, _: bool) -> io::Result<File> {
        none()
    }
    pub fn viewer_volume(_: &File) -> io::Result<()> {
        none()
    }
    pub fn same_directory(_: &File, _: &File) -> bool {
        false
    }
    pub fn plain_dir(_: &File) -> io::Result<()> {
        none()
    }
    pub fn plain_file(_: &File) -> io::Result<bool> {
        none()
    }

    pub fn single_link(_: &File) -> io::Result<bool> {
        none()
    }

    pub fn sweep_temps(_: &File, _: impl Fn(&str) -> bool, _: bool) -> io::Result<()> {
        none()
    }
    pub fn id(_: &File) -> io::Result<String> {
        none()
    }
    pub fn device(_: &File) -> io::Result<u64> {
        none()
    }
    pub fn child_dir(_: &File, _: &str, _: super::Make, _: bool) -> io::Result<File> {
        none()
    }
    pub fn read_child(_: &File, _: &str) -> io::Result<File> {
        none()
    }
    pub fn entries(_: &File) -> io::Result<Vec<(String, super::EntryKind)>> {
        none()
    }
    pub fn open_file(_: &File, _: &str, _: super::FileAccess) -> io::Result<File> {
        none()
    }
    pub fn create_new(_: &File, _: &str, _: bool) -> io::Result<File> {
        none()
    }
    pub fn rename(_: &File, _: &File, _: &File, _: &str, _: &str, _: bool) -> io::Result<()> {
        none()
    }
    pub fn remove_file(_: &File, _: &File, _: &str) {}
    pub fn remove_tree(_: &File, _: File, _: &str, _: u64) -> io::Result<()> {
        none()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn a_disappearing_entry_does_not_abort_account_enumeration() {
        use std::fs;
        let root = base("vanishing-account-entry");
        fs::create_dir(root.join("work")).unwrap();
        fs::create_dir(root.join("gone")).unwrap();
        fs::write(root.join("work.lock"), []).unwrap();
        let held = Dir::open_itself(&root).unwrap();
        let names = held
            .named_directories(|name| {
                if name == "work.lock" {
                    fs::remove_file(root.join(name)).unwrap();
                    return false;
                }
                if name == "gone" {
                    fs::remove_dir(root.join(name)).unwrap();
                }
                true
            })
            .unwrap();
        assert_eq!(names, ["work"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn file_viewer_refuses_autofs_and_network_filesystem_types() {
        for kind in [0x0187, 0x6969, 0xff53_4d42, 0x6573_5546] {
            assert!(!sys::viewer_local_type(kind));
        }
        assert!(sys::viewer_local_type(0xef53));
    }

    use super::*;
    use std::io::{Read, Write};

    fn base(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("luna-held-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A junction on Windows (no privilege needed), a symlink elsewhere.
    fn link_dir(link: &Path, target: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success()));
    }

    fn unlink_dir(link: &Path) {
        let _ = std::fs::remove_dir(link).or_else(|_| std::fs::remove_file(link));
    }

    #[cfg(windows)]
    #[test]
    fn account_editor_rejects_nonlocal_root_before_the_account_walk() {
        use crate::desktop::volume::{direct_disk_target, local_drive};
        let unc = Path::new(r"\\server\share\accounts");
        let mapped = Path::new(r"Z:\accounts");
        let never = |_: &File| -> io::Result<bool> { panic!("a nonlocal path was opened") };
        assert!(Dir::open_local_windows_root(unc, local_drive, never).is_err());
        assert!(Dir::open_local_windows_root(mapped, |_| direct_disk_target(r"\Device\LanmanRedirector\server\share"), never).is_err());

        let base = base("editor-nonlocal");
        let target = base.join("target");
        let link = base.join("junction");
        std::fs::create_dir(&target).unwrap();
        link_dir(&link, &target);
        let target_id = Dir::open_followed(&target).unwrap().id().unwrap();
        let result = Dir::open_local_windows_root(&link, local_drive, |file| {
            assert_eq!(Dir::file_id(file)?, target_id);
            // Stand in for a nonlocal volume reported for the resolved handle.
            Ok(false)
        });
        assert!(result.err().unwrap().to_string().contains("needs a local volume"));
        unlink_dir(&link);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A folder held keeps its identity; what is reached through it is in
    /// it, whatever the link that led there leads to now.
    #[test]
    fn a_held_folder_is_the_one_opened_whatever_the_link_does_after() {
        let b = base("retarget");
        let (one, two, link) = (b.join("one"), b.join("two"), b.join("lib"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        link_dir(&link, &one);
        let held = Dir::open_followed(&link).unwrap();
        let id = held.id().unwrap();
        assert_eq!(Dir::open_followed(&one).unwrap().id().unwrap(), id);
        // Retargeted: the path leads to another folder, of another id.
        unlink_dir(&link);
        link_dir(&link, &two);
        assert_ne!(Dir::open_followed(&link).unwrap().id().unwrap(), id);
        // Written through the handle, the file lands where it was held.
        let mut f = held.create_new("a.tmp", false).unwrap();
        f.write_all(b"x").unwrap();
        held.rename(&held, &f, "a.tmp", "a.md", false).unwrap();
        drop(f);
        assert!(one.join("a.md").is_file() && !two.join("a.md").exists());
        // As itself, the link is refused.
        assert!(Dir::open_itself(&link).is_err());
        unlink_dir(&link);
        drop(held);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn a_rename_that_may_not_replace_leaves_what_is_there() {
        let b = base("noreplace");
        let held = Dir::open_itself(&b).unwrap();
        std::fs::write(b.join("a.md"), "theirs").unwrap();
        let mut f = held.create_new("a.tmp", false).unwrap();
        f.write_all(b"mine").unwrap();
        let e = held.rename(&held, &f, "a.tmp", "a.md", false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read(b.join("a.md")).unwrap(), b"theirs");
        held.rename(&held, &f, "a.tmp", "a.md", true).unwrap();
        drop(f);
        assert_eq!(std::fs::read(b.join("a.md")).unwrap(), b"mine");
        // Made new only: a name taken is not opened.
        assert!(held.create_new("a.md", true).is_err());
        drop(held);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn a_move_between_held_directories_does_not_replace_an_existing_file() {
        let b = base("cross-directory-move");
        let target_path = b.join("target");
        std::fs::create_dir(&target_path).unwrap();
        std::fs::write(b.join("old.md"), "source").unwrap();
        std::fs::write(target_path.join("main.md"), "existing").unwrap();
        let source = Dir::open_itself(&b).unwrap();
        let target = source.child_dir("target", false).unwrap().unwrap();

        let e = source.move_file("old.md", &target, "main.md").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read(b.join("old.md")).unwrap(), b"source");
        assert_eq!(std::fs::read(target_path.join("main.md")).unwrap(), b"existing");

        source.move_file("old.md", &target, "moved.md").unwrap();
        assert!(!b.join("old.md").exists());
        assert_eq!(std::fs::read(target_path.join("moved.md")).unwrap(), b"source");
        drop((source, target));
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn links_in_a_held_folder_are_refused_as_folders_and_files() {
        let b = base("links");
        let out = b.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("SKILL.md"), "outside").unwrap();
        let lib = b.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        link_dir(&lib.join("skills"), &out);
        let held = Dir::open_itself(&lib).unwrap();
        assert!(held.child_dir("skills", false).is_err());
        assert!(held.child_dir("skills", true).is_err());
        assert!(held.child_dir("none", false).unwrap().is_none());
        let made = held.child_dir("made", true).unwrap().unwrap();
        assert!(made.open_file("SKILL.md").unwrap().is_none());
        std::fs::write(lib.join("made").join("SKILL.md"), "v1").unwrap();
        let mut text = String::new();
        made.open_file("SKILL.md").unwrap().unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "v1");
        assert!(held.open_file("../out").is_err() && held.child_dir("a/b", true).is_err());
        unlink_dir(&lib.join("skills"));
        drop((held, made));
        let _ = std::fs::remove_dir_all(&b);
    }

    /// A tree removed through its handle: bound to the id it was asked
    /// about, a link inside removed as itself and what it leads to left.
    #[test]
    fn a_tree_goes_as_held_and_no_further() {
        let b = base("tree");
        let (parent, out) = (b.join("claude"), b.join("out"));
        std::fs::create_dir_all(parent.join("work").join("deep")).unwrap();
        std::fs::write(parent.join("work").join("deep").join("a.json"), "{}").unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("keep.json"), "{}").unwrap();
        link_dir(&parent.join("work").join("link"), &out);
        let ro = parent.join("work").join("ro.txt");
        std::fs::write(&ro, "r").unwrap();
        let mut perms = std::fs::metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&ro, perms).unwrap();
        let held = Dir::open_itself(&parent).unwrap();
        let id = held.child_dir("work", false).unwrap().unwrap().id().unwrap();
        // Replaced between the question and the removal: refused, all kept.
        std::fs::rename(parent.join("work"), b.join("aside")).unwrap();
        std::fs::create_dir_all(parent.join("work")).unwrap();
        assert!(held.remove_tree("work", Some(&id)).unwrap_err().to_string().contains("replaced"));
        assert!(parent.join("work").is_dir());
        std::fs::remove_dir(parent.join("work")).unwrap();
        std::fs::rename(b.join("aside"), parent.join("work")).unwrap();
        // The one asked about goes, with nothing past its link.
        assert!(held.remove_tree("work", Some(&id)).unwrap());
        assert!(!parent.join("work").exists());
        assert!(out.join("keep.json").is_file());
        assert!(!held.remove_tree("work", None).unwrap());
        // A link at the name itself is refused, and what it leads to stays.
        link_dir(&parent.join("work"), &out);
        assert!(held.remove_tree("work", None).is_err());
        assert!(out.join("keep.json").is_file());
        unlink_dir(&parent.join("work"));
        drop(held);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// A mount inside a tree is found by its device: the removal stops there.
    #[test]
    fn another_device_is_not_removed_into() {
        assert!(same_device(7, 7, "x").is_ok());
        assert!(same_device(7, 8, "mnt").unwrap_err().to_string().contains("mounted"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn deletion_refuses_a_same_device_proc_bind_mount() {
        let parent = File::open("/proc").unwrap();
        let child = File::open("/proc/sys").unwrap();
        assert_eq!(sys::device(&parent).unwrap(), sys::device(&child).unwrap());
        // Docker mounts /proc/sys separately. Some native Linux
        // installations expose it on the parent mount instead.
        if mount(&parent).unwrap() != mount(&child).unwrap() {
            assert!(sys::check_mount(&parent, &child, "sys").unwrap_err().to_string().contains("mounted"));
        } else {
            assert!(sys::check_mount(&File::open("/").unwrap(), &parent, "proc").is_err());
        }
    }
}
