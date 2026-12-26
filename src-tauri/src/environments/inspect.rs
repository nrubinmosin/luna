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
        Ok(info) if info.is_dir() => match fs::read_dir(dir)?.next().transpose()? {
            None => Ok(()),
            Some(entry) if entry.file_type()?.is_file() => Err(io::Error::new(ErrorKind::AlreadyExists, super::driver::LOST)),
            Some(_) => Err(io::Error::other("Invalid keeper evidence.")),
        },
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

fn inspect(data: &Path, dir: &Path, stop: bool) -> io::Result<Option<File>> {
    let Some(lock) = singleton(dir)? else { return Ok(None) };
    match fs::symlink_metadata(dir.join("core.json")) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        // Under both locks, stale discovery alone cannot be a live
        // core. A stop still requires no ties and a clean namespace.
        Ok(info) if stop && info.is_file() => {}
        Ok(info) if info.is_file() => return Err(io::Error::new(ErrorKind::AlreadyExists, super::driver::LOST)),
        Ok(_) => return Err(io::Error::other("Invalid guest discovery file.")),
    }
    no_ties(data)?;
    Ok(Some(lock))
}

// The verified init child exits with the entire namespace. Unlink the
// disposable inspector while it still runs, only by its own identity.
pub(super) fn retire_inspector(data: &Path) -> io::Result<()> {
    retire(data, &std::env::current_exe()?, &File::open("/proc/self/exe")?)
}

fn retire(data: &Path, exe: &Path, running: &File) -> io::Result<()> {
    let name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if exe.parent() != Some(data) || !name.strip_prefix("luna-").is_some_and(|s| super::hex(s, 64)) {
        return Err(io::Error::other("Invalid temporary inspector path"));
    }
    let dir = crate::held::Dir::open_itself(data)?;
    dir.remove_staged(running, name);
    if dir.open_file(name)?.is_some() {
        return Err(io::Error::other("Could not remove the temporary inspector"));
    }
    dir.sync()
}

pub(crate) fn run(data: &Path) -> io::Result<()> {
    use super::update::Stop;
    let args = std::env::args_os().skip(2).collect::<Vec<_>>();
    let legacy = args.len() == 1 && args[0] == "--stop-legacy-temporary";
    let mode = match args.as_slice() {
        [] => None,
        [flag] if flag == "--stop" => Some(Stop::Coreless),
        [flag] if flag == "--stop-temporary" || legacy => Some(Stop::TemporaryInspector(data)),
        _ => return Err(io::Error::other("invalid inspection mode")),
    };
    if legacy {
        return retire_on_failure(legacy_layout(data).and_then(|()| run_locked(data, mode)), || retire_inspector(data));
    }
    crate::core_volume::init(data).map_err(io::Error::other)?;
    if crate::ipc::GuestIdentity::of_this_process().is_none() {
        return Err(io::Error::other("Missing Docker guest identity"));
    }
    run_locked(data, mode)
}

fn retire_on_failure(result: io::Result<()>, retire: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if result.is_err() {
        retire()?;
    }
    result
}

fn legacy_layout(data: &Path) -> io::Result<()> {
    use super::{EnvironmentId, GUEST_ENV, GUEST_VOLUME, VOLUME_PARENT};
    use crate::held::Dir;
    let invalid = || io::Error::other("Invalid legacy environment inspection path");
    EnvironmentId::try_from(std::env::var(GUEST_ENV).map_err(|_| invalid())?).map_err(|_| invalid())?;
    let volume = data.parent().filter(|_| data.file_name().is_some_and(|name| name == "luna")).ok_or_else(invalid)?;
    let named = volume.parent().filter(|_| volume.file_name().is_some_and(|name| name == "_data")).ok_or_else(invalid)?;
    if named.parent() != Some(Path::new(VOLUME_PARENT))
        || std::env::var_os(GUEST_VOLUME).as_deref() != Some(volume.as_os_str())
        || volume.canonicalize()?.as_path() != volume
    {
        return Err(invalid());
    }
    let parent = Dir::viewer_root(named)?;
    let root = parent.browser_child("_data")?;
    if parent.same_mount(&root)? || !root.same_mount(&root.browser_child("luna")?)? {
        return Err(invalid());
    }
    Ok(())
}

/// A stop refused without a core leaves its reason in the guest's log too.
fn run_locked(data: &Path, mode: Option<super::update::Stop<'_>>) -> io::Result<()> {
    let stop = mode.is_some();
    look_or_stop(data, mode).inspect_err(|why| {
        if stop {
            crate::log::warn("environments", &format!("a stop was refused: {why}"));
        }
    })
}

fn look_or_stop(data: &Path, mode: Option<super::update::Stop<'_>>) -> io::Result<()> {
    let dir = crate::ipc::core_dir();
    let _seal = start_gate(&dir, false)?;
    let singleton = match inspect(data, &dir, mode.is_some()) {
        Err(err) if mode.is_none() && err.kind() == ErrorKind::AlreadyExists => {
            println!("{}", if dir.join("quit").try_exists()? { "quit-pending" } else { "lost" });
            return Ok(());
        }
        result => result?,
    };
    let Some(mode) = mode else {
        println!(
            "{}",
            if singleton.is_none() {
                "live"
            } else if dir.join("quit").try_exists()? {
                "quit"
            } else {
                "idle"
            }
        );
        return Ok(());
    };
    let _singleton = singleton.ok_or_else(|| io::Error::other("Guest core is running"))?;
    super::update::stop_container(mode).map_err(io::Error::other)?;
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
    fn invalid_legacy_layout_still_retires_the_inspector() {
        let root = tempfile::tempdir().unwrap();
        let staged = root.path().join(format!("luna-{}", "c".repeat(64)));
        let running = File::create(&staged).unwrap();
        let error = retire_on_failure(legacy_layout(root.path()), || retire(root.path(), &staged, &running)).unwrap_err();
        assert_eq!(error.to_string(), "Invalid legacy environment inspection path");
        assert!(!staged.exists());
    }

    #[test]
    fn temporary_inspector_can_only_unlink_its_own_hash_named_file() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let original = data.join("luna");
        let staged = data.join(format!("luna-{}", "c".repeat(64)));
        let registered = File::create(&original).unwrap();
        let running = File::create(&staged).unwrap();
        assert!(retire(data, &original, &registered).is_err());
        assert!(retire(data, &staged, &registered).is_err());
        assert!(staged.exists());
        retire(data, &staged, &running).unwrap();
        assert!(!staged.exists());
        std::os::unix::fs::symlink(&original, &staged).unwrap();
        assert!(retire(data, &staged, &registered).is_err());
        assert!(staged.is_symlink() && original.is_file());
    }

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
        let idle = inspect(data, &dir, false).unwrap().unwrap();
        assert!(inspect(data, &dir, false).unwrap().is_none());
        drop(idle);
        fs::write(dir.join("core.json"), b"stale").unwrap();
        assert!(inspect(data, &dir, false).is_err());
        assert!(inspect(data, &dir, true).unwrap().is_some());
        fs::remove_file(dir.join("core.json")).unwrap();
        fs::create_dir(data.join("tied-jobs")).unwrap();
        assert!(inspect(data, &dir, false).unwrap().is_some());
        fs::write(data.join("tied-jobs/job.json"), b"").unwrap();
        assert!(inspect(data, &dir, false).is_err());
        assert!(inspect(data, &dir, true).is_err());
        fs::remove_file(data.join("tied-jobs/job.json")).unwrap();
        std::os::unix::fs::symlink("missing", dir.join("core.json")).unwrap();
        assert!(inspect(data, &dir, true).is_err());
        assert!(inspect(data, &dir, false).is_err());
    }
}
