//! Host update requests and the guest admission that precedes replacement.

use super::{digest, hex, EnvironmentId, EnvironmentRecord, ImageDescriptor};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub id: EnvironmentId,
    pub expected_container_id: String,
    pub expected_digest: String,
    pub offered_digest: String,
    pub expected_revision: u64,
}

impl Request {
    pub(super) fn check(&self, record: &EnvironmentRecord) -> Result<(), String> {
        if !hex(&self.expected_container_id, 64)
            || !digest(&self.expected_digest)
            || !digest(&self.offered_digest)
            || self.id != record.id
            || record.container_id.as_deref() != Some(&self.expected_container_id)
            || record.image_digest != self.expected_digest
        {
            return Err("The environment changed. Check for an update again.".into());
        }
        Ok(())
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Recover {
    pub id: EnvironmentId,
    pub nonce: String,
    pub candidate_digest: String,
    pub expected_revision: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecoveryOffer {
    pub nonce: String,
    pub candidate_digest: String,
}

pub(crate) struct Row {
    pub record: EnvironmentRecord,
    pub supported: bool,
    /// The core in it is not of this build, or not known to be.
    pub needs_core_refresh: bool,
    pub fingerprint: String,
    pub removing: bool,
    pub status: &'static str,
    pub probe_error: Option<String>,
    pub removable: bool,
    pub forget_resources: Option<Vec<String>>,
    pub recovery: Option<RecoveryOffer>,
    pub provisioning: Option<Provisioning>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Provisioning {
    LegacyLayout,
    RetryCreation,
    MissingReceipt,
    WrongVolume,
    ReplacedVolume,
    NameConflict,
    UnknownRecovery,
    ImageUnavailable,
}

pub(crate) const MAINTENANCE_VERSION: u32 = 1;
pub(super) const INSTALLER_LABEL: &str = "io.github.nrubinmosin.luna.installer-contract";
pub(super) const INSTALLER_VERSION: &str = "1";
pub(super) const RECREATE: &str = "Remove this environment and create it again to enable updates.";

pub(super) fn guest_supports(id: &EnvironmentId, welcome: &crate::ipc::Welcome) -> bool {
    welcome.maintenance == MAINTENANCE_VERSION && welcome.guest.as_ref() == Some(&crate::ipc::GuestIdentity::expected(id.clone().into()))
}

pub(crate) fn advances(record: &EnvironmentRecord, image: &ImageDescriptor) -> bool {
    image.image_version > record.image_version && image.digest != record.image_digest
}

pub(crate) fn installer_advertised(image: &ImageDescriptor) -> bool {
    image.installer_contract == MAINTENANCE_VERSION
}

pub(crate) fn offered_digest<'a>(record: &EnvironmentRecord, image: &'a ImageDescriptor, refresh: bool) -> Option<&'a str> {
    (advances(record, image) || (refresh && image.image_version == record.image_version && image.digest == record.image_digest))
        .then_some(image.digest.as_str())
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Progress {
    CheckingImage,
    PullingImage,
    CancelingPull,
    Creating,
    Starting,
    Removing,
    Downloading,
    CheckingActivity,
    Replacing,
    CheckingReplacement,
    Restoring,
    Updating,
    Refreshing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) enum Phase {
    Planned,
    Stopping,
    Creating,
    Probing,
    Verified,
    Renaming,
    RollingBack,
}

impl Phase {
    pub(super) fn verified(self) -> bool {
        matches!(self, Self::Verified | Self::Renaming)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Journal {
    pub phase: Phase,
    pub was_running: bool,
    pub nonce: String,
    pub image_id: String,
    pub digest: String,
    pub version: u32,
    pub core_hash: String,
    pub candidate: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control: bool,
    #[serde(default, skip_serializing_if = "super::store::no_seed")]
    pub seed_version: u16,
    #[serde(flatten)]
    pub extra: super::store::Extra,
}

impl Journal {
    pub fn valid(&self) -> bool {
        hex(&self.nonce, 32)
            && digest(&self.image_id)
            && digest(&self.digest)
            && hex(&self.core_hash, 64)
            && self.candidate.as_ref().is_none_or(|id| hex(id, 64))
            && (self.phase == Phase::RollingBack || ((self.phase == Phase::Probing || self.phase.verified()) == self.candidate.is_some()))
    }
}

static COMMANDS: std::sync::RwLock<()> = std::sync::RwLock::new(());
static COMMANDS_CLOSING: AtomicBool = AtomicBool::new(false);

pub(crate) fn guest_command() -> Result<Option<std::sync::RwLockReadGuard<'static, ()>>, String> {
    if crate::core_volume::root().is_none() {
        return Ok(None);
    }
    command_ticket().map(Some)
}

fn command_ticket() -> Result<std::sync::RwLockReadGuard<'static, ()>, String> {
    let refused = || "The environment is preparing an image update.".to_owned();
    if COMMANDS_CLOSING.load(Ordering::Acquire) {
        return Err(refused());
    }
    let ticket = COMMANDS.try_read().map_err(|_| refused())?;
    if COMMANDS_CLOSING.load(Ordering::Acquire) {
        return Err(refused());
    }
    Ok(ticket)
}

#[cfg(any(test, target_os = "linux"))]
struct CommandSeal;

#[cfg(any(test, target_os = "linux"))]
impl CommandSeal {
    fn take() -> Result<Self, String> {
        if COMMANDS_CLOSING.swap(true, Ordering::AcqRel) {
            return Err(BUSY.into());
        }
        Ok(Self)
    }
}

#[cfg(any(test, target_os = "linux"))]
impl Drop for CommandSeal {
    fn drop(&mut self) {
        COMMANDS_CLOSING.store(false, Ordering::Release);
    }
}

#[cfg(target_os = "linux")]
pub(super) fn closing() -> bool {
    COMMANDS_CLOSING.load(Ordering::Acquire)
}

/// Owned by exactly one control connection. Unseal, EOF, a protocol
/// error and lease expiry all release the same guards.
#[cfg(target_os = "linux")]
pub(super) struct Maintenance {
    _seal: IdleSeal,
    _commands: std::sync::RwLockWriteGuard<'static, ()>,
    _closing: CommandSeal,
    _starting: std::fs::File,
    _leaving: crate::agents::Leaving,
}

#[cfg(target_os = "linux")]
impl Maintenance {
    pub fn take(dir: &std::path::Path) -> Result<Self, String> {
        let leaving = crate::agents::admit_shutdown(None, false)?;
        let starting = super::inspect::start_gate(dir, false).map_err(|_| BUSY)?;
        let closing = CommandSeal::take()?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let commands = loop {
            match COMMANDS.try_write() {
                Ok(commands) => break commands,
                Err(_) if std::time::Instant::now() >= until => return Err(BUSY.into()),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        let seal = IdleSeal::take()?;
        Ok(Self { _seal: seal, _commands: commands, _closing: closing, _starting: starting, _leaving: leaving })
    }

    pub fn for_stop(dir: &std::path::Path) -> Result<Self, String> {
        let held = Self::take(dir)?;
        if crate::core_volume::root().is_some() {
            Self::prepare_process_scan()?;
            guest_anchor()?;
        }
        Ok(held)
    }

    fn prepare_process_scan() -> Result<(), String> {
        if !crate::keeper::retire_idle_keeper(std::time::Duration::from_secs(2)) {
            return Err(BUSY.into());
        }
        super::inspect::no_ties(&crate::paths::data_dir()).map_err(|_| BUSY.into())
    }

    pub fn stop(self) -> Result<(), String> {
        Self::prepare_process_scan()?;
        crate::agents::save_chats();
        crate::background::save();
        stop_container(Stop::Live)?;
        std::mem::forget(self);
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(super) enum Stop<'a> {
    Live,
    Coreless,
    TemporaryInspector(&'a std::path::Path),
}

#[cfg(target_os = "linux")]
pub(super) fn stop_container(mode: Stop<'_>) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let anchor = guest_anchor()?;
    // The verified entrypoint exiting takes this PID namespace with it.
    // Keep both locks through exit. Leave no stale discovery on next boot.
    let discovery = crate::ipc::discovery_file();
    if let Stop::TemporaryInspector(data) = mode {
        super::inspect::retire_inspector(data).map_err(unverified_process)?;
    }
    let saved = if matches!(mode, Stop::Live) {
        let bytes = crate::secret::read_private(&discovery, 4096).map_err(unverified_process)?.ok_or(BUSY)?;
        std::fs::remove_file(&discovery).map_err(unverified_process)?;
        Some(bytes)
    } else {
        None
    };
    // SAFETY: anchor is an owned pidfd and a null siginfo is allowed.
    if unsafe { libc::syscall(libc::SYS_pidfd_send_signal, anchor.as_raw_fd(), libc::SIGTERM, std::ptr::null::<libc::siginfo_t>(), 0) } != 0
    {
        let error = std::io::Error::last_os_error();
        if let Some(bytes) = saved {
            crate::secret::write_private(&discovery, &bytes).map_err(unverified_process)?;
        }
        return Err(error.to_string());
    }
    Ok(())
}

#[cfg(all(windows, luna_test))]
pub(crate) fn seal_fixture_shutdown() -> Result<(), String> {
    std::mem::forget(IdleSeal::take()?);
    Ok(())
}

#[cfg(any(target_os = "linux", all(windows, luna_test)))]
struct IdleSeal(Option<crate::background::Closed>);

#[cfg(any(target_os = "linux", all(windows, luna_test)))]
impl IdleSeal {
    fn take() -> Result<Self, String> {
        crate::starts::set_update(true);
        let mut seal = Self(None);
        seal_starts()?;
        seal.0 = Some(crate::background::close_if_left_only().ok_or(BUSY)?);
        let panes = crate::pty::manager();
        idle(panes.live_count(), panes.removals_pending(), crate::background::running())?;
        Ok(seal)
    }
}

#[cfg(any(test, target_os = "linux", all(windows, luna_test)))]
fn seal_starts() -> Result<(), String> {
    crate::starts::seal(std::time::Duration::from_secs(3)).map_err(|_| BUSY.into())
}

#[cfg(any(target_os = "linux", all(windows, luna_test)))]
impl Drop for IdleSeal {
    fn drop(&mut self) {
        if let Some(closed) = self.0.take() {
            closed.reopen();
        }
        crate::starts::set_update(false);
    }
}

// An open chat's CLI may be at work without a word to Luna, so an idle one
// counts like any other (`idle`), Claude Code's as Codex's.
pub(super) const BUSY: &str =
    "This environment is in use. An open chat counts, even an idle one: end it with /exit. Let sign-ins, helpers, and removals finish. \
     If Luna cannot open its chats, stop its container in Docker Desktop instead.";
pub(super) const OUTSIDE_WORK: &str = "A process outside Luna's sessions is still running: ";

#[cfg(any(test, target_os = "linux", all(windows, luna_test)))]
fn idle(panes: usize, removals: usize, helpers: usize) -> Result<(), String> {
    if (panes, removals, helpers) == (0, 0, 0) {
        Ok(())
    } else {
        Err(BUSY.into())
    }
}

#[cfg(target_os = "linux")]
fn guest_anchor() -> Result<std::os::fd::OwnedFd, String> {
    use std::path::Path;

    if std::fs::read_link("/proc/1/exe").map_err(unverified_process)? != Path::new("/usr/bin/tini") {
        return Err("Cannot verify the environment's init process".into());
    }
    let exe = std::env::current_exe().map_err(unverified_process)?;
    let children = std::fs::read_to_string("/proc/1/task/1/children").map_err(unverified_process)?;
    let mut anchor = None;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    for (count, path) in std::fs::read_dir("/proc").map_err(unverified_process)?.enumerate() {
        if count >= 1024 || std::time::Instant::now() >= deadline {
            return Err("Cannot verify all environment processes within the maintenance limit".into());
        }
        let path = path.map_err(unverified_process)?.path();
        let Some(pid) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.parse::<u32>().ok()) else { continue };
        if pid == 1 || pid == std::process::id() {
            continue;
        }
        inspect_guest_process(pid, &path, &exe, &children, &mut anchor)?;
    }
    anchor.ok_or_else(|| "Cannot verify the environment's idle entrypoint".into())
}

#[cfg(target_os = "linux")]
fn unverified_process(e: std::io::Error) -> String {
    format!("Cannot verify an idle environment: {e}")
}

#[cfg(target_os = "linux")]
fn guest_ancestors(path: &std::path::Path) -> impl Iterator<Item = u32> {
    fn parent(path: &std::path::Path) -> Option<u32> {
        let stat = std::fs::read_to_string(path.join("stat")).ok()?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok().filter(|pid| *pid > 1)
    }
    std::iter::successors(parent(path), |pid| parent(std::path::Path::new(&format!("/proc/{pid}")))).take(32)
}

#[cfg(target_os = "linux")]
fn terminal_process(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut env = Vec::new();
    // Read the exec environment, including for a surviving child reparented to init.
    std::fs::File::open(path.join("environ")).and_then(|f| f.take(128 * 1024).read_to_end(&mut env)).is_ok() && has_terminal_mark(&env)
}

#[cfg(any(test, target_os = "linux"))]
fn has_terminal_mark(env: &[u8]) -> bool {
    env.split_inclusive(|&byte| byte == 0).any(|entry| entry.strip_suffix(&[0]) == Some(super::process::TERMINAL_MARK.as_bytes()))
}

#[cfg(target_os = "linux")]
pub(crate) fn inspect_guest_process(
    pid: u32,
    path: &std::path::Path,
    core: &std::path::Path,
    init_children: &str,
    anchor: &mut Option<std::os::fd::OwnedFd>,
) -> Result<(), String> {
    use std::{io::Read, os::fd::FromRawFd, path::Path};
    // SAFETY: pid names a procfs entry in this PID namespace.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        let e = std::io::Error::last_os_error();
        return if e.raw_os_error() == Some(libc::ESRCH) { Ok(()) } else { Err(unverified_process(e)) };
    }
    // SAFETY: pidfd_open returned a new descriptor.
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
    let exe = match std::fs::read_link(path.join("exe")) {
        Ok(exe) => exe,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && crate::keeper::inspect_start(pid as i32).ok() == Some(None) => return Ok(()),
        Err(e) => return Err(unverified_process(e)),
    };
    let mut argv = Vec::new();
    std::fs::File::open(path.join("cmdline")).and_then(|f| f.take(4097).read_to_end(&mut argv)).map_err(unverified_process)?;
    if exe == Path::new("/usr/bin/sleep")
        && argv == b"/usr/bin/sleep\0infinity\0"
        && init_children.split_whitespace().any(|child| child.parse::<u32>() == Ok(pid))
        && anchor.is_none()
    {
        *anchor = Some(fd);
        Ok(())
    } else if verify_guest_relay(core, &exe, &argv).is_ok()
        || terminal_process(path)
        || guest_ancestors(path).any(|parent| terminal_process(Path::new(&format!("/proc/{parent}"))))
    {
        Ok(())
    } else {
        let program = exe.file_name().unwrap_or(exe.as_os_str()).to_string_lossy();
        let name: String = program.chars().take(24).flat_map(char::escape_default).collect();
        Err(format!("{OUTSIDE_WORK}{name}. Close it and retry."))
    }
}

#[cfg(any(test, target_os = "linux"))]
fn verify_guest_relay(core: &std::path::Path, exe: &std::path::Path, argv: &[u8]) -> Result<(), String> {
    if exe == core && matches!(argv.split(|&b| b == 0).collect::<Vec<_>>().as_slice(), [_, b"relay" | b"relay-ui" | b"relay-control", []]) {
        Ok(())
    } else {
        Err(BUSY.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn terminal_mark_admits_the_shell_its_child_and_a_reparented_survivor() {
        use std::{
            io::BufRead,
            path::PathBuf,
            process::{Command, Stdio},
            time::{Duration, Instant},
        };

        let mut shell = Command::new("/bin/sh")
            .args(["-c", "/usr/bin/sleep 8 & marked=$!; env -u LUNA_TERMINAL /usr/bin/sleep 8 & echo \"$marked $!\"; read -r line"])
            .env("LUNA_TERMINAL", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = shell.stdin.take();
        let parent = shell.id();
        let pids = std::io::BufReader::new(shell.stdout.take().unwrap()).lines().next().unwrap().unwrap();
        let children: Vec<u32> = pids.split_whitespace().map(|pid| pid.parse().unwrap()).collect();
        let proc = |pid| PathBuf::from(format!("/proc/{pid}"));
        let check = |pid| inspect_guest_process(pid, &proc(pid), &std::env::current_exe().unwrap(), "", &mut None);
        let until = Instant::now() + Duration::from_secs(3);
        for &pid in &children {
            while !std::fs::read_link(proc(pid).join("exe")).is_ok_and(|exe| exe == std::path::Path::new("/usr/bin/sleep")) {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(terminal_process(&proc(parent)));
        assert!(!terminal_process(&proc(children[1])));
        for pid in [parent, children[0], children[1]] {
            assert!(check(pid).is_ok());
        }
        drop(input);
        shell.wait().unwrap();
        assert!(!guest_ancestors(&proc(children[0])).any(|pid| pid == parent));
        assert!(terminal_process(&proc(children[0])));
        assert!(check(children[0]).is_ok());
        assert!(check(children[1]).unwrap_err().starts_with(OUTSIDE_WORK));
        // The two short-lived sleeps are reaped by the test container's init.
    }

    #[test]
    fn terminal_mark_requires_a_complete_environment_entry() {
        assert!(has_terminal_mark(b"HOME=/home/agent\0LUNA_TERMINAL=1\0"));
        for env in [&b"LUNA_TERMINAL=1"[..], b"OTHER=LUNA_TERMINAL=1\0", b"LUNA_TERMINAL=10\0", b"LUNA_TERMINAL=0\0"] {
            assert!(!has_terminal_mark(env));
        }
    }

    #[test]
    fn guest_maintenance_refuses_late_requests_and_reopens_on_abort() {
        let _turn = crate::agents::stops_for_test();
        let earlier = command_ticket().unwrap();
        let closing = CommandSeal::take().unwrap();
        assert!(command_ticket().is_err());
        assert!(CommandSeal::take().is_err());
        assert!(COMMANDS.try_write().is_err());
        drop(earlier);
        let sealed = COMMANDS.try_write().unwrap();
        assert!(command_ticket().is_err());
        drop(sealed);
        drop(closing);
        assert!(command_ticket().is_ok());
    }

    #[test]
    fn every_kind_of_registered_guest_work_refuses_admission() {
        for (panes, removals, helpers) in [(1, 0, 0), (0, 1, 0), (0, 0, 1)] {
            assert_eq!(idle(panes, removals, helpers).unwrap_err(), BUSY);
        }
        assert_eq!(idle(0, 0, 0), Ok(()));
    }

    #[test]
    fn guest_maintenance_refuses_unknown_processes_after_keeper_retirement() {
        use std::path::Path;
        let core = Path::new("/guest/luna");
        assert_eq!(verify_guest_relay(core, core, b"luna\0relay\0"), Ok(()));
        assert_eq!(verify_guest_relay(core, core, b"luna\0relay-control\0"), Ok(()));
        assert_eq!(verify_guest_relay(core, core, b"luna\0relay-ui\0"), Ok(()));
        for (exe, argv) in [
            (core, b"luna-keeper\0--keep-ties\0".as_slice()),
            (Path::new("/usr/bin/sleep"), b"luna\0relay\0".as_slice()),
            (core, b"luna\0relay\0unexpected\0".as_slice()),
        ] {
            assert_eq!(verify_guest_relay(core, exe, argv), Err(BUSY.into()));
        }
    }

    #[test]
    fn competing_guest_start_is_refused_or_published_before_idle() {
        use std::{sync::mpsc::sync_channel, time::Duration};
        let _alone = crate::agents::stops_for_test();
        let id = "environment-maintenance-launch";
        crate::starts::under_update_for_test(id);
        let (ready, admitted) = sync_channel(0);
        let (release, proceed) = sync_channel(0);
        let (registered, panes) = sync_channel(1);
        let (sealing, sealed) = sync_channel(1);
        std::thread::scope(|s| {
            let launch = s.spawn(move || {
                let ticket = crate::starts::launching(id).unwrap();
                ready.send(()).unwrap();
                proceed.recv().unwrap();
                let child = ticket
                    .create(|| {
                        std::process::Command::new(std::env::current_exe().unwrap())
                            .args(["--exact", "environments::update::tests::guest_start_child", "--ignored"])
                            .stdout(std::process::Stdio::null())
                            .spawn()
                    })
                    .unwrap()
                    .unwrap();
                assert!(ticket.register(child, |child| registered.send(child).unwrap()).is_ok());
            });
            admitted.recv().unwrap();
            crate::starts::set_update(true);
            assert!(crate::starts::launching(id).is_err());
            let stop = s.spawn(move || sealing.send(seal_starts()).unwrap());
            let waited = sealed.recv_timeout(Duration::from_millis(20));
            release.send(()).unwrap();
            launch.join().unwrap();
            let ran_early = waited.is_ok();
            let result = waited.unwrap_or_else(|_| sealed.recv_timeout(Duration::from_secs(3)).unwrap());
            stop.join().unwrap();
            crate::starts::set_update(false);
            let published = panes.try_recv();
            let decision = idle(usize::from(published.is_ok()), 0, 0);
            let mut child = published.unwrap();
            assert!(child.wait().unwrap().success());
            assert!(!ran_early, "the idle check ran before a start published");
            assert_eq!(result, Ok(()));
            assert_eq!(decision.unwrap_err(), BUSY);
        });
    }

    #[test]
    #[ignore = "spawned by the competing start test"]
    fn guest_start_child() {}
}
