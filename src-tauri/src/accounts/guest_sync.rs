//! Continuity of a guest account between enumeration and admission.

use super::{create_in, guest_child, AccountInfo, CreatedAccount, GuestProvider, Provider};
use crate::held::Dir;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, LazyLock, Mutex, Weak,
};

// Only pending snapshots keep their epoch alive. The same edit lock surrounds
// capture, invalidation and admission. No epoch is read or written on disk.
static EPOCHS: LazyLock<Mutex<HashMap<PathBuf, Weak<AtomicBool>>>> = LazyLock::new(Mutex::default);

fn epoch(root: &Path) -> Arc<AtomicBool> {
    let mut epochs = EPOCHS.lock().unwrap_or_else(|e| e.into_inner());
    epochs.retain(|_, token| token.strong_count() != 0);
    if let Some(token) = epochs.get(root).and_then(Weak::upgrade) {
        return token;
    }
    let token = Arc::new(AtomicBool::new(true));
    epochs.insert(root.to_owned(), Arc::downgrade(&token));
    token
}

pub(super) fn invalidate(root: &Path) {
    let mut epochs = EPOCHS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(token) = epochs.remove(root).and_then(|token| token.upgrade()) {
        token.store(false, Ordering::Relaxed);
    }
}

pub(crate) fn create(root: &Path, provider: Provider, name: String) -> Result<CreatedAccount, String> {
    let _editing = crate::account_settings::editing()?;
    invalidate(root);
    create_in(root, provider, name)
}

#[cfg(test)]
pub(crate) fn delete_for_test(root: &Path, dir: &Path, id: &str) -> Result<(), String> {
    let _editing = crate::account_settings::editing()?;
    super::remove_under_root(root.to_owned(), root, dir, Some(id))
}

#[cfg(test)]
pub(crate) fn rename_for_test(root: &Path, from: &Path, to: &str, id: &str) -> Result<(), String> {
    let _editing = crate::account_settings::editing()?;
    super::rename_in(root, from, to, id).map(|_| ())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    id: String,
    birth: (i64, u32),
}

#[cfg(test)]
pub(crate) fn simulated_identity(birth: i64) -> Identity {
    Identity { id: "1:123".into(), birth: (birth, 0) }
}

pub(crate) fn identity(dir: &Dir) -> Result<Identity, String> {
    let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: AT_EMPTY_PATH asks about this open descriptor, and stat is writable.
    let rc = unsafe { libc::statx(dir.as_fd().as_raw_fd(), c"".as_ptr(), libc::AT_EMPTY_PATH, libc::STATX_BTIME, stat.as_mut_ptr()) };
    if rc != 0 {
        return Err(format!("cannot verify account birth time: {}", io::Error::last_os_error()));
    }
    // SAFETY: a successful statx initialized the output.
    let stat = unsafe { stat.assume_init() };
    if stat.stx_mask & libc::STATX_BTIME == 0 {
        return Err("the filesystem does not report account birth time".into());
    }
    Ok(Identity { id: dir.id().map_err(|e| e.to_string())?, birth: (stat.stx_btime.tv_sec, stat.stx_btime.tv_nsec) })
}

pub(crate) struct Account {
    pub info: AccountInfo,
    pub identity: Result<Identity, String>,
}

pub(crate) struct Snapshot<'a> {
    tree: &'a GuestProvider,
    admission: Result<Admission, String>,
}

struct Admission {
    epoch: Arc<AtomicBool>,
    watch: Watch,
}

impl GuestProvider {
    pub(crate) fn sync_snapshot(
        &self,
        identify: &impl Fn(&Dir) -> Result<Identity, String>,
        open_watch: impl FnOnce(&Dir) -> io::Result<Watch>,
        editing: Result<&crate::account_settings::Editing, String>,
    ) -> Result<(Snapshot<'_>, Vec<Account>), String> {
        let admission = (|| {
            editing?;
            let epoch = epoch(self.path.parent().expect("the provider is under the accounts root"));
            let watch = open_watch(&self.dir).map_err(|e| format!("cannot watch the provider folder: {e}"))?;
            Ok(Admission { epoch, watch })
        })();
        let accounts = self.accounts(|info, dir| Account { info, identity: dir.and_then(|dir| identify(&dir)) })?;
        Ok((Snapshot { tree: self, admission }, accounts))
    }
}

impl Snapshot<'_> {
    pub(crate) fn reopen(&self, account: &Account, identify: &impl Fn(&Dir) -> Result<Identity, String>) -> Result<Dir, String> {
        let name = &account.info.name;
        if !self.admission.as_ref().map_err(Clone::clone)?.epoch.load(Ordering::Relaxed) {
            return Err("Luna changed the accounts since enumeration; nothing was written".into());
        }
        let expected = account.identity.as_ref().map_err(Clone::clone)?;
        if let Some(dir) = guest_child(&self.tree.dir, name)? {
            if &identify(&dir)? == expected {
                return Ok(dir);
            }
        }
        Err(format!("The account \"{name}\" was moved or replaced; nothing was written"))
    }

    // Drain after reopening both directories. A recycled inode can have the
    // same birth timestamp (Linux can assign several creates the same tick),
    // but its old entry had to be removed before its inode could be reused.
    pub(crate) fn check_entries(&mut self) -> Result<(), String> {
        let watch = &mut self.admission.as_mut().map_err(|e| e.clone())?.watch;
        if let Err(e) = watch.drain() {
            let reason = format!("cannot verify account directory changes: {e}");
            self.admission = Err(reason.clone());
            return Err(reason);
        }
        Ok(())
    }
}

pub(crate) struct Watch(Box<dyn Read>);

fn supports_notifications(fs: u32) -> bool {
    // Linux's magic.h: ext2/3/4, XFS, Btrfs, overlayfs, tmpfs. A quiet
    // inotify queue does not prove continuity on network or FUSE mounts.
    matches!(fs, 0xef53 | 0x5846_5342 | 0x9123_683e | 0x794c_7630 | 0x0102_1994)
}

impl Watch {
    const ENTRY_CHANGES: u32 = libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;

    pub(crate) fn new(dir: &Dir) -> io::Result<Self> {
        let provider = dir.as_fd().as_raw_fd();
        let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
        // SAFETY: provider is held open, and info points to a writable buffer.
        if unsafe { libc::fstatfs(provider, info.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fstatfs initialized info on success.
        let fs = unsafe { info.assume_init() }.f_type as u32;
        if !supports_notifications(fs) {
            return Err(io::Error::other("the filesystem does not have known local directory notifications"));
        }
        let path = std::ffi::CString::new(format!("/proc/self/fd/{provider}")).expect("a numeric descriptor");
        // SAFETY: these are valid inotify flags. The result is a new descriptor.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd is newly owned.
        let file = unsafe { File::from_raw_fd(fd) };
        let mask = libc::IN_ONLYDIR | Self::ENTRY_CHANGES | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF;
        // SAFETY: path is NUL-terminated and the open Dir keeps its descriptor live.
        if unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(Box::new(file)))
    }

    #[cfg(test)]
    pub(crate) fn simulated_event(mask: u32, name: &[u8]) -> Self {
        // The Linux inotify header has four 32-bit fields, then the
        // NUL-terminated name padded to the header's alignment.
        let len = if name.is_empty() { 0 } else { (name.len() + 1).next_multiple_of(size_of::<libc::inotify_event>()) };
        let wd = if mask == libc::IN_Q_OVERFLOW { -1_i32 } else { 1 };
        let mut bytes = [wd.to_ne_bytes(), mask.to_ne_bytes(), 0_u32.to_ne_bytes(), (len as u32).to_ne_bytes()].concat();
        bytes.extend_from_slice(name);
        bytes.resize(size_of::<libc::inotify_event>() + len, 0);
        Self(Box::new(io::Cursor::new(bytes)))
    }

    fn drain(&mut self) -> io::Result<()> {
        let mut buf = [0; 16384];
        // Do not wait on a busy producer.
        for _ in 0..4 {
            let n = match self.0.read(&mut buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                result => result?,
            };
            let mut events = &buf[..n];
            let header = size_of::<libc::inotify_event>();
            while events.len() >= header {
                // SAFETY: the slice contains the whole header, which has only integer fields.
                let event = unsafe { events.as_ptr().cast::<libc::inotify_event>().read_unaligned() };
                let end = header + event.len as usize;
                let lost = libc::IN_IGNORED | libc::IN_UNMOUNT | libc::IN_MOVE_SELF | libc::IN_DELETE_SELF;
                if end > events.len() || event.mask & lost != 0 {
                    return Err(io::Error::other("the provider watch lost continuity"));
                }
                if event.mask & libc::IN_Q_OVERFLOW != 0 {
                    return Err(io::Error::other("the provider watch queue overflowed"));
                }
                // Casefold can change the spelling, and a rename over an
                // empty account can report only a move-in on this directory.
                if event.mask & Self::ENTRY_CHANGES != 0 {
                    return Err(io::Error::other("the provider watch saw an entry removed or moved"));
                }
                events = &events[end..];
            }
            if n == 0 || !events.is_empty() {
                break;
            }
        }
        Err(io::Error::other("the provider watch could not be drained within its limit"))
    }
}

#[cfg(test)]
#[test]
fn guest_sync_accepts_local_notification_filesystems_only() {
    for fs in [0xef53, 0x5846_5342, 0x9123_683e, 0x794c_7630, 0x0102_1994] {
        assert!(supports_notifications(fs), "{fs:#x}");
    }
    // NFS, CIFS, FUSE (including virtiofs), 9p, and an unknown type.
    for fs in [0x6969, 0xff53_4d42, 0x6573_5546, 0x0102_1997, 0] {
        assert!(!supports_notifications(fs), "{fs:#x}");
    }
}
