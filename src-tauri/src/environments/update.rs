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
            return Err("another stop or update holds the core's requests".into());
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

// A refusal here goes to the guest's log as it is worded. The host hears the
// ones that open with `OUTSIDE_WORK`, and of the rest that it is busy.
#[cfg(target_os = "linux")]
impl Maintenance {
    pub fn take(dir: &std::path::Path) -> Result<Self, String> {
        let leaving = crate::agents::admit_shutdown(None, false)?;
        let starting = super::inspect::start_gate(dir, false).map_err(|e| format!("a start holds the environment: {e}"))?;
        let closing = CommandSeal::take()?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let commands = loop {
            match COMMANDS.try_write() {
                Ok(commands) => break commands,
                Err(_) if std::time::Instant::now() >= until => return Err("a request to the core is still running".into()),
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
            return Err("the keeper still holds a helper's jobs".into());
        }
        super::inspect::no_ties(&crate::paths::data_dir()).map_err(|e| format!("a helper's jobs are not known to be over: {e}"))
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
    let (anchor, agents) = guest_anchor()?;
    // The verified entrypoint exiting takes this PID namespace with it.
    // Keep both locks through exit. Leave no stale discovery on next boot.
    let discovery = crate::ipc::discovery_file();
    if let Stop::TemporaryInspector(data) = mode {
        super::inspect::retire_inspector(data).map_err(unverified_process)?;
    }
    let saved = if matches!(mode, Stop::Live) {
        let bytes =
            crate::secret::read_private(&discovery, 4096).map_err(unverified_process)?.ok_or("the core's discovery file is gone")?;
        std::fs::remove_file(&discovery).map_err(unverified_process)?;
        Some(bytes)
    } else {
        None
    };
    for pid in agents {
        crate::log::info(
            "environments",
            &format!("the environment stops with an ssh-agent left in it (pid {pid}), known by its name alone"),
        );
    }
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
        seal.0 = Some(crate::background::close_if_left_only().ok_or("a helper is in a turn")?);
        let panes = crate::pty::manager();
        idle(panes.live_count(), panes.removals_pending(), crate::background::running())?;
        Ok(seal)
    }
}

#[cfg(any(test, target_os = "linux", all(windows, luna_test)))]
fn seal_starts() -> Result<(), String> {
    crate::starts::seal(std::time::Duration::from_secs(3)).map_err(|_| "a session is still starting".into())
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
/// For a guest that counted no work and then was busy to a stop: it may be a
/// moment's work, and one from before the refusal named what it could not read
/// says nothing of a program that holds it.
pub(super) const UNNAMED: &str =
    "This environment is in use. Try again in a moment. If it still is, a program left running in it, such as an ssh-agent, may hold it: \
     end that program, or stop the environment's container in Docker Desktop, which ends everything in it. \
     Its ~/.luna/luna.log says why if its core is newer than 0.32.0.";
/// The same for a seal alone, which looks at no program and knows no cause.
pub(super) const MOMENTARY: &str = "This environment is in use. Try again in a moment.";
pub(super) const OUTSIDE_WORK: &str = "A process outside Luna's sessions is still running: ";
/// Opens a refusal where the kernel would not let the scan look, so nothing is
/// known to run.
pub(super) const UNCHECKED: &str = "Luna could not look at the programs in this environment: ";

#[cfg(any(test, target_os = "linux", all(windows, luna_test)))]
fn idle(panes: usize, removals: usize, helpers: usize) -> Result<(), String> {
    if (panes, removals, helpers) == (0, 0, 0) {
        Ok(())
    } else {
        Err(format!("work is open: sessions {panes}, removals {removals}, helpers {helpers}"))
    }
}

/// The entrypoint, whose end is the container's, and the ssh-agents that end
/// with it.
#[cfg(target_os = "linux")]
fn guest_anchor() -> Result<(std::os::fd::OwnedFd, Vec<u32>), String> {
    use std::path::Path;

    if std::fs::read_link("/proc/1/exe").map_err(unverified_process)? != Path::new("/usr/bin/tini") {
        return Err("Cannot verify the environment's init process".into());
    }
    let exe = std::env::current_exe().map_err(unverified_process)?;
    let children = std::fs::read_to_string("/proc/1/task/1/children").map_err(unverified_process)?;
    let mut anchor = None;
    let mut agents = Vec::new();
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
        if inspect_guest_process(pid, &path, &exe, &children, &mut anchor)? == Passed::SshAgent {
            agents.push(pid);
        }
    }
    Ok((anchor.ok_or("Cannot verify the environment's idle entrypoint")?, agents))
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

/// A process that may end with the container.
#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Passed {
    /// Told by its program or by the terminal it came from, or ended already.
    Known,
    /// The container's own, which `inspect_guest_process` hands to its caller.
    Entrypoint,
    /// Told by its name alone (`ssh_agent`).
    SshAgent,
}

/// Whether a process whose program the kernel would not name is an ssh-agent.
///
/// ssh-agent makes itself non-dumpable to guard its keys, which closes
/// `/proc/<pid>/exe` and `environ` to its own user too. The kernel vouches
/// for that and for the user, not for the name: another program that hides
/// itself and takes both names passes as well, and so does a file named
/// ssh-agent that its user may run and not read. Accepted
/// (docs/security/threat-model.md, B8), since this scan keeps work from being
/// ended by accident and `LUNA_TERMINAL=1` waives it for anything. One that
/// can be read is held to what it runs, whatever its name.
#[cfg(target_os = "linux")]
fn ssh_agent(path: &std::path::Path) -> bool {
    use std::io::Read;
    const NAME: &[u8] = b"ssh-agent";
    let read = |file: &str| {
        let mut text = Vec::new();
        let _ = std::fs::File::open(path.join(file)).and_then(|f| f.take(4096).read_to_end(&mut text));
        text
    };
    let argv = read("cmdline");
    // Whole: cut short, a longer name could end in this one.
    let program = argv.iter().position(|&b| b == 0).map(|end| &argv[..end]).unwrap_or_default();
    // SAFETY: geteuid has no preconditions.
    let own = unsafe { libc::geteuid() }.to_string();
    let status = read("status");
    let mut users = status.split(|&b| b == b'\n').filter_map(|line| line.strip_prefix(b"Uid:"));
    read("comm").strip_suffix(b"\n") == Some(NAME)
        && program.rsplit(|&b| b == b'/').next() == Some(NAME)
        && users.next().is_some_and(|ids| String::from_utf8_lossy(ids).split_whitespace().eq([own.as_str(); 4]))
}

/// How long a process that would refuse a stop may take to finish ending. The
/// scan looks at its own limit before it goes on to the next.
#[cfg(target_os = "linux")]
const ENDING_TAKES: std::time::Duration = std::time::Duration::from_millis(200);

/// Whether all of a process has ended, waited for up to `within`. Its pidfd
/// turns readable with its last thread (pidfd_open(2)), where /proc shows it a
/// zombie as soon as the first one is over, whatever the others still do.
/// Anything the kernel does not say is no end.
#[cfg(target_os = "linux")]
fn ended(process: &std::os::fd::OwnedFd, within: std::time::Duration) -> bool {
    use std::os::fd::AsRawFd;
    let until = std::time::Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now()).as_millis() as i32;
        let mut poll = libc::pollfd { fd: process.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: poll is one initialized pollfd over a descriptor borrowed for the call.
        match unsafe { libc::poll(&mut poll, 1, left) } {
            -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
            ready => return ready > 0 && poll.revents & libc::POLLIN != 0,
        }
    }
}

/// The refusal over a process by the name the kernel has for it.
#[cfg(target_os = "linux")]
fn process_by_name(pid: u32, path: &std::path::Path, more: &str) -> String {
    let comm = std::fs::read(path.join("comm")).unwrap_or_default();
    match String::from_utf8_lossy(&comm).trim() {
        "" => outside_process(&format!("process {pid}"), more),
        name => outside_process(name, more),
    }
}

#[cfg(target_os = "linux")]
fn unread_process(pid: u32, path: &std::path::Path) -> String {
    process_by_name(pid, path, ", whose program Luna cannot read")
}

/// A process that gave no pidfd: gone where the kernel or /proc says that it is
/// not there. Any other error is the call's, and says nothing of the process.
#[cfg(target_os = "linux")]
fn without_pidfd(error: std::io::Error, path: &std::path::Path) -> Result<Passed, String> {
    let gone = error.raw_os_error() == Some(libc::ESRCH)
        || std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    if gone {
        return Ok(Passed::Known);
    }
    Err(format!(
        "{UNCHECKED}the system call pidfd_open failed: {error}. Nothing was stopped. \
         Stopping its container in Docker Desktop ends everything in it."
    ))
}

#[cfg(target_os = "linux")]
fn outside_process(name: &str, more: &str) -> String {
    let name: String = name.chars().take(24).flat_map(char::escape_default).collect();
    format!("{OUTSIDE_WORK}{name}{more}. Close it and retry.")
}

#[cfg(target_os = "linux")]
pub(crate) fn inspect_guest_process(
    pid: u32,
    path: &std::path::Path,
    core: &std::path::Path,
    init_children: &str,
    anchor: &mut Option<std::os::fd::OwnedFd>,
) -> Result<Passed, String> {
    use std::os::fd::FromRawFd;
    // SAFETY: pid names a procfs entry in this PID namespace.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return without_pidfd(std::io::Error::last_os_error(), path);
    }
    // SAFETY: pidfd_open returned a new descriptor.
    let process = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
    // Held from before the first read: a process that has not ended after the
    // last one had this pid all along, so nothing read was another's.
    let found = look_at_process(pid, path, core, init_children, anchor.is_none());
    if found == Ok(Passed::Entrypoint) {
        *anchor = Some(process);
        return found;
    }
    settled(found, &process, pid, path)
}

/// What was found of a process, held to what it is after the reads.
#[cfg(target_os = "linux")]
fn settled(found: Result<Passed, String>, process: &std::os::fd::OwnedFd, pid: u32, path: &std::path::Path) -> Result<Passed, String> {
    let found = match found {
        Ok(Passed::SshAgent) if ended(process, std::time::Duration::ZERO) => return Ok(Passed::Known),
        // `ssh-agent command` hides itself, leaves the agent to a child and
        // becomes the command, with no other pid. The agent keeps all of the
        // arguments, so they do not tell the two apart: the name does, again.
        Ok(Passed::SshAgent) if !ssh_agent(path) => Err(process_by_name(pid, path, "")),
        found => found,
    };
    match found {
        Err(_) if ended(process, ENDING_TAKES) => Ok(Passed::Known),
        found => found,
    }
}

#[cfg(target_os = "linux")]
fn look_at_process(
    pid: u32,
    path: &std::path::Path,
    core: &std::path::Path,
    init_children: &str,
    no_anchor: bool,
) -> Result<Passed, String> {
    use std::{io::Read, path::Path};
    let exe = match std::fs::read_link(path.join("exe")) {
        Ok(exe) => exe,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && ssh_agent(path) => return Ok(Passed::SshAgent),
        Err(_) => return Err(unread_process(pid, path)),
    };
    let mut argv = Vec::new();
    if std::fs::File::open(path.join("cmdline")).and_then(|f| f.take(4097).read_to_end(&mut argv)).is_err() {
        return Err(unread_process(pid, path));
    }
    if exe == Path::new("/usr/bin/sleep")
        && argv == b"/usr/bin/sleep\0infinity\0"
        && init_children.split_whitespace().any(|child| child.parse::<u32>() == Ok(pid))
        && no_anchor
    {
        Ok(Passed::Entrypoint)
    } else if verify_guest_relay(core, &exe, &argv).is_ok()
        || terminal_process(path)
        || guest_ancestors(path).any(|parent| terminal_process(Path::new(&format!("/proc/{parent}"))))
    {
        Ok(Passed::Known)
    } else {
        Err(outside_process(&exe.file_name().unwrap_or(exe.as_os_str()).to_string_lossy(), ""))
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

    #[cfg(target_os = "linux")]
    struct Running(std::process::Child);

    #[cfg(target_os = "linux")]
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cfg(target_os = "linux")]
    impl Running {
        fn look(&self) -> Result<Passed, String> {
            let pid = self.0.id();
            let path = std::path::PathBuf::from(format!("/proc/{pid}"));
            inspect_guest_process(pid, &path, &std::env::current_exe().unwrap(), "", &mut None)
        }

        /// Once `ready` holds of its folder in /proc.
        fn when(self, ready: impl Fn(&std::path::Path) -> bool) -> Self {
            let path = std::path::PathBuf::from(format!("/proc/{}", self.0.id()));
            let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !ready(&path) {
                assert!(std::time::Instant::now() < until, "the process did not come up");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            self
        }

        /// The kernel hides a set-id program, as Debian's ssh-agent is, a
        /// moment before its arguments are there.
        fn unreadable(self) -> Self {
            self.when(|path| {
                std::fs::read_link(path.join("exe")).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                    && std::fs::read(path.join("cmdline")).is_ok_and(|argv| !argv.is_empty())
            })
        }

        /// This test binary as another program, at `test` below, which goes by
        /// `comm` and `argv0`.
        fn as_program(test: &str, comm: &str, argv0: &str) -> Self {
            use std::os::unix::process::CommandExt;
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg0(argv0)
                .args(["--exact", &format!("environments::update::tests::{test}"), "--ignored"])
                .env("LUNA_PROGRAM_TEST", comm)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            Self(child)
        }

        /// A program that hides itself as ssh-agent does.
        fn hidden(comm: &str, argv0: &str) -> Self {
            Self::as_program("hidden_program", comm, argv0).unreadable()
        }

        /// Once /proc shows it a zombie, not reaped here.
        fn zombie(self) -> Self {
            self.when(|path| {
                let stat = std::fs::read_to_string(path.join("stat")).unwrap();
                stat.rsplit_once(')').unwrap().1.trim_start().starts_with('Z')
            })
        }

        fn pidfd(&self) -> std::os::fd::OwnedFd {
            use std::os::fd::FromRawFd;
            // SAFETY: the child is not reaped, so the pid is its own, and the call
            // returns a new descriptor.
            unsafe {
                let fd = libc::syscall(libc::SYS_pidfd_open, self.0.id(), 0);
                assert!(fd >= 0);
                std::os::fd::OwnedFd::from_raw_fd(fd as i32)
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "spawned by the tests of a program that hides itself"]
    fn hidden_program() {
        let Some(comm) = std::env::var_os("LUNA_PROGRAM_TEST") else { return };
        std::fs::write("/proc/self/comm", comm.as_encoded_bytes()).unwrap();
        // As `ssh-agent command` becomes the command.
        extern "C" fn becomes_sleep(_: libc::c_int) {
            let argv = [c"sleep".as_ptr(), c"30".as_ptr(), std::ptr::null()];
            // SAFETY: execv may be called in a handler, and argv ends in a null.
            unsafe { libc::execv(c"/usr/bin/sleep".as_ptr(), argv.as_ptr()) };
        }
        // SAFETY: the handler makes one system call.
        assert_ne!(unsafe { libc::signal(libc::SIGUSR1, becomes_sleep as *const () as libc::sighandler_t) }, libc::SIG_ERR);
        // SAFETY: PR_SET_DUMPABLE takes one integer.
        assert_eq!(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) }, 0);
        std::thread::sleep(std::time::Duration::from_secs(30));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "spawned by the test of a program whose first thread is over"]
    fn program_without_its_first_thread() {
        let Some(comm) = std::env::var_os("LUNA_PROGRAM_TEST") else { return };
        std::fs::write("/proc/self/comm", comm.as_encoded_bytes()).unwrap();
        extern "C" fn over(_: libc::c_int) {
            // SAFETY: exit, unlike exit_group, ends the calling thread alone.
            unsafe { libc::syscall(libc::SYS_exit, 0) };
        }
        // The harness runs a test in a thread of its own and waits in the first.
        // SAFETY: the handler makes one system call, and the signal goes to a
        // thread of this process, the one with its pid.
        unsafe {
            assert_ne!(libc::gettid(), libc::getpid());
            assert_ne!(libc::signal(libc::SIGUSR1, over as *const () as libc::sighandler_t), libc::SIG_ERR);
            assert_eq!(libc::syscall(libc::SYS_tgkill, libc::getpid(), libc::getpid(), libc::SIGUSR1), 0);
        }
        std::thread::sleep(std::time::Duration::from_secs(30));
        std::process::exit(0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_whose_first_thread_is_over_is_at_work_until_its_last_is() {
        let program = Running::as_program("program_without_its_first_thread", "half-gone", "half-gone").zombie();
        assert_eq!(program.look().unwrap_err(), format!("{OUTSIDE_WORK}half-gone, whose program Luna cannot read. Close it and retry."));
        let process = program.pidfd();
        assert!(!ended(&process, std::time::Duration::ZERO));
        // SAFETY: the child is not reaped, so the pid is its own.
        assert_eq!(unsafe { libc::kill(program.0.id() as i32, libc::SIGKILL) }, 0);
        assert!(ended(&process, std::time::Duration::from_secs(10)));
        assert_eq!(program.look(), Ok(Passed::Known), "ended, if not reaped");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_ssh_agent_does_not_hold_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let child = std::process::Command::new("ssh-agent")
            .arg("-D")
            .arg("-a")
            .arg(dir.path().join("agent.sock"))
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("the test image has openssh-client");
        let agent = Running(child).unreadable();
        assert_eq!(agent.look(), Ok(Passed::SshAgent));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_ssh_agent_that_becomes_a_command_during_the_look_is_refused() {
        let program = Running::hidden("ssh-agent", "ssh-agent");
        let (pid, process) = (program.0.id(), program.pidfd());
        let path = std::path::PathBuf::from(format!("/proc/{pid}"));
        let look = || look_at_process(pid, &path, std::path::Path::new("/guest/luna"), "", true);
        assert_eq!(look(), Ok(Passed::SshAgent));
        assert_eq!(settled(Ok(Passed::SshAgent), &process, pid, &path), Ok(Passed::SshAgent));
        // SAFETY: the child is not reaped, so the pid is its own.
        assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGUSR1) }, 0);
        let _program = program.when(|path| std::fs::read(path.join("comm")).is_ok_and(|comm| comm == b"sleep\n"));
        assert!(!ended(&process, std::time::Duration::ZERO), "the pidfd does not tell the two apart");
        let why = settled(Ok(Passed::SshAgent), &process, pid, &path).unwrap_err();
        assert_eq!(why, format!("{OUTSIDE_WORK}sleep. Close it and retry."));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_ssh_agents_command_is_refused_and_the_agent_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let child = std::process::Command::new("ssh-agent")
            .arg("-a")
            .arg(dir.path().join("agent.sock"))
            .args(["/usr/bin/sleep", "30"])
            .spawn()
            .expect("the test image has openssh-client");
        let command = Running(child).when(|path| std::fs::read_link(path.join("exe")).is_ok_and(|exe| exe.ends_with("sleep")));
        assert_eq!(command.look().unwrap_err(), format!("{OUTSIDE_WORK}sleep. Close it and retry."));
        let pid = command.0.id();
        let children = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap();
        let agent: u32 = children.trim().parse().unwrap();
        let path = std::path::PathBuf::from(format!("/proc/{agent}"));
        // Its arguments hold the command as well.
        assert!(std::fs::read(path.join("cmdline")).unwrap().ends_with(b"/usr/bin/sleep\x0030\0"));
        assert_eq!(inspect_guest_process(agent, &path, std::path::Path::new("/guest/luna"), "", &mut None), Ok(Passed::SshAgent));
        // SAFETY: a child of the live command, which does not wait for it.
        unsafe { libc::kill(agent as i32, libc::SIGKILL) };
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pidfd_that_cannot_be_had_names_no_program() {
        use std::{io::Error, path::Path};
        let here = Path::new("/proc/self");
        for code in [libc::ENOSYS, libc::EPERM, libc::EMFILE] {
            let why = without_pidfd(Error::from_raw_os_error(code), here).unwrap_err();
            assert!(why.starts_with(&format!("{UNCHECKED}the system call pidfd_open failed: ")), "{why}");
            assert!(why.contains(&format!("(os error {code})")) && !why.contains("Close it"), "{why}");
        }
        assert_eq!(without_pidfd(Error::from_raw_os_error(libc::ESRCH), here), Ok(Passed::Known));
        // Older kernels say EINVAL of one that is being reaped.
        let ended = || Error::from_raw_os_error(libc::EINVAL);
        assert_eq!(without_pidfd(ended(), Path::new("/proc/0")), Ok(Passed::Known));
        // A lookup that fails is not an absence.
        assert!(without_pidfd(ended(), Path::new("/proc/version/1")).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_only_has_the_name_of_an_ssh_agent_is_refused() {
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        // The kernel takes the name from the link, and still tells the program.
        let named = dir.path().join("ssh-agent");
        std::os::unix::fs::symlink("/usr/bin/sleep", &named).unwrap();
        let child = std::process::Command::new(&named).arg0("ssh-agent").arg("30").spawn().unwrap();
        let program = Running(child).when(|path| std::fs::read(path.join("comm")).is_ok_and(|comm| comm == b"ssh-agent\n"));
        assert_eq!(program.look().unwrap_err(), format!("{OUTSIDE_WORK}sleep. Close it and retry."));
        for (comm, argv0) in [("ssh-agent", "worker"), ("worker", "ssh-agent"), ("ssh-agent", "ssh-agent-2")] {
            let program = Running::hidden(comm, argv0);
            assert_eq!(program.look().unwrap_err(), format!("{OUTSIDE_WORK}{comm}, whose program Luna cannot read. Close it and retry."));
        }
        // A path longer than what is read of it, cut right after that name.
        let cut = format!("{}ssh-agent-worker", "/".repeat(4096 - "ssh-agent".len()));
        assert!(Running::hidden("ssh-agent", &cut).look().is_err());
        // The limit of it, accepted (`ssh_agent`): told apart from one known by
        // its program, for the log.
        assert_eq!(Running::hidden("ssh-agent", "ssh-agent").look(), Ok(Passed::SshAgent));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_that_cannot_be_read_is_named_and_not_told_as_a_chat() {
        let why = Running::hidden("key\nkeeper", "key-keeper").look().unwrap_err();
        assert_eq!(why, format!("{OUTSIDE_WORK}key\\nkeeper, whose program Luna cannot read. Close it and retry."));
        assert!(luna_window::held_by_work(&why));
        let mut ended = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let path = std::path::PathBuf::from(format!("/proc/{}", ended.id()));
        ended.wait().unwrap();
        let look = inspect_guest_process(ended.id(), &path, std::path::Path::new("/guest/luna"), "", &mut None);
        assert_eq!(look, Ok(Passed::Known));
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
            let why = format!("work is open: sessions {panes}, removals {removals}, helpers {helpers}");
            assert_eq!(idle(panes, removals, helpers).unwrap_err(), why);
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
            assert_eq!(decision.unwrap_err(), "work is open: sessions 1, removals 0, helpers 0");
        });
    }

    #[test]
    #[ignore = "spawned by the competing start test"]
    fn guest_start_child() {}
}
