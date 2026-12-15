//! Coreless inspection runs as the guest user, without launching the core,
//! its keeper, the hub, or any of the restore paths.
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

fn lock_file(path: &Path) -> io::Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Invalid guest lock"));
    }
    Ok(file)
}

/// Every contender holds a shared lock from before spawn through
/// discovery. A maintenance decision requires exclusive access.
pub(crate) fn start_gate(dir: &Path, shared: bool) -> io::Result<File> {
    let file = lock_file(&dir.join("guest-start.lock"))?;
    let until = std::time::Instant::now() + std::time::Duration::from_millis(750);
    loop {
        match if shared { file.try_lock_shared() } else { file.try_lock() } {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(15))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(file)
}

pub(super) fn no_ties(data: &Path) -> io::Result<()> {
    let dir = data.join("tied-jobs");
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(info) if info.is_dir() && fs::read_dir(dir)?.next().is_none() => Ok(()),
        Ok(_) => Err(io::Error::other("Cannot rule out keeper work")),
    }
}

fn singleton(dir: &Path) -> io::Result<Option<File>> {
    let lock = lock_file(&dir.join("core.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

fn inspect(data: &Path, dir: &Path) -> io::Result<Option<File>> {
    let Some(lock) = singleton(dir)? else { return Ok(None) };
    match fs::symlink_metadata(dir.join("core.json")) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(info) if info.is_file() => return Err(io::Error::new(ErrorKind::AlreadyExists, super::driver::LOST)),
        Ok(_) => return Err(io::Error::other("Invalid guest discovery file.")),
    }
    no_ties(data)?;
    Ok(Some(lock))
}

pub(crate) fn run(data: &Path, stop: bool) -> io::Result<()> {
    crate::core_volume::init(data).map_err(io::Error::other)?;
    if crate::ipc::GuestIdentity::of_this_process().is_none() {
        return Err(io::Error::other("Missing Docker guest identity"));
    }
    let dir = crate::ipc::core_dir();
    let _seal = start_gate(&dir, false)?;
    let singleton = match inspect(data, &dir) {
        Err(err) if !stop && err.kind() == ErrorKind::AlreadyExists => {
            println!("lost");
            return Ok(());
        }
        result => result?,
    };
    if !stop {
        println!("{}", if singleton.is_some() { "idle" } else { "live" });
        return Ok(());
    }
    let _singleton = singleton.ok_or_else(|| io::Error::other("Guest core is running"))?;
    super::update::stop_container(false).map_err(io::Error::other)?;
    // The namespace must end with both locks held.
    loop {
        std::thread::park();
    }
}

/// A probe leaves no work to restore. Remove only its own discovery
/// while no other core can publish one.
pub(crate) fn clear_probe(pid: u32) -> io::Result<()> {
    let Some(_lock) = singleton(&crate::ipc::core_dir())? else { return Ok(()) };
    let path = crate::ipc::discovery_file();
    let Some(bytes) = crate::secret::read_private(&path, 4096)? else { return Ok(()) };
    if matches!(crate::ipc::Found::parse(&bytes), Some(crate::ipc::Found::Current(found)) if found.pid == pid) {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_requires_exclusive_start_and_singleton_locks_and_no_evidence_of_work() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let dir = data.join("core");
        fs::create_dir(&dir).unwrap();
        let pending = start_gate(&dir, true).unwrap();
        assert!(start_gate(&dir, false).is_err());
        drop(pending);
        let _seal = start_gate(&dir, false).unwrap();
        assert!(start_gate(&dir, true).is_err());
        let idle = inspect(data, &dir).unwrap().unwrap();
        assert!(inspect(data, &dir).unwrap().is_none());
        drop(idle);
        fs::write(dir.join("core.json"), b"stale").unwrap();
        assert!(inspect(data, &dir).is_err());
        fs::remove_file(dir.join("core.json")).unwrap();
        fs::create_dir(data.join("tied-jobs")).unwrap();
        assert!(inspect(data, &dir).unwrap().is_some());
        fs::write(data.join("tied-jobs/job.json"), b"").unwrap();
        assert!(inspect(data, &dir).is_err());
        std::os::unix::fs::symlink("missing", dir.join("core.json")).unwrap();
        assert!(inspect(data, &dir).is_err());
    }
}
