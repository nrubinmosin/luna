//! A handle that survives an orderly core exit when a job still has members.
//! Windows keeps the members in their job, but cannot open a job from a pid
//! and removes even a named job from its namespace on its last handle close.

use super::{filetime_100ns, Job};
use std::io::{self, BufRead, Read, Write};
use std::os::windows::{
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::CommandExt,
};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Security::{GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS};
use windows::Win32::System::JobObjects::{
    JobObjectBasicAccountingInformation, QueryInformationJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, SetEvent, WaitForSingleObject,
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, PROCESS_ACCESS_RIGHTS, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};

const FLAG: &str = "--keep-job";
const EMPTY: &str = "empty\n";
pub const KEPT_JOBS_DIR: &str = "kept-jobs";

/// The name of an owner-only handoff file. The keeper inherits its open
/// output, so its command line needs neither a path nor a job identity.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct KeptJob(String);

pub enum Pickup {
    Open { job: Job, release: KeeperRelease },
    Empty,
    Unknown { keeper_alive: bool },
}

/// Pins the keeper whose release was requested. A zero-time poll is enough
/// to know when the keeper can no longer hold the job open.
pub struct KeeperRelease(OwnedHandle);

impl KeeperRelease {
    pub fn finished(&self) -> bool {
        // SAFETY: the owned process handle stays open through the poll.
        unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 0) == WAIT_OBJECT_0 }
    }
}

/// The OS loader increments KUSER_SHARED_DATA.BootId on each boot attempt.
/// It is independent of clock changes and of the boot-loader entry GUID.
fn boot_id() -> u32 {
    const SHARED_DATA: usize = 0x7ffe_0000;
    const BOOT_ID_OFFSET: usize = 0x2c4;
    // SAFETY: Windows maps KUSER_SHARED_DATA read-only at this address in
    // user-mode processes. BootId is an aligned ULONG at offset 0x2c4.
    unsafe { std::ptr::read_volatile((SHARED_DATA + BOOT_ID_OFFSET) as *const u32) }
}

fn logon_id() -> Option<u64> {
    let mut token = HANDLE::default();
    let mut stats = TOKEN_STATISTICS::default();
    let mut returned = 0;
    // SAFETY: the current process is a pseudo-handle. The opened token is
    // owned here, and the output matches the fixed-size information class.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let _token = OwnedHandle::from_raw_handle(token.0);
        GetTokenInformation(token, TokenStatistics, Some((&raw mut stats).cast()), size_of::<TOKEN_STATISTICS>() as u32, &mut returned)
            .ok()?;
    }
    let id = stats.AuthenticationId;
    Some((u64::from(id.HighPart as u32) << 32) | u64::from(id.LowPart))
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct JobSession {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logon: Option<u64>,
}

impl JobSession {
    pub fn current() -> Self {
        Self { boot: Some(boot_id()), logon: logon_id() }
    }

    /// Fast Startup can keep the boot identifier, but logs off the user.
    /// Old receipts and snapshots may have neither identifier.
    pub fn ended_before(self, current: Self) -> bool {
        matches!((self.boot, current.boot), (Some(saved), Some(now)) if saved != now)
            || matches!((self.logon, current.logon), (Some(saved), Some(now)) if saved != now)
    }
}

fn created(process: HANDLE) -> windows::core::Result<u64> {
    let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the process handle is open and the outputs are local.
    unsafe { GetProcessTimes(process, &mut c, &mut x, &mut k, &mut u)? };
    Ok(filetime_100ns(c))
}

fn duplicate(source: HANDLE, value: HANDLE, target: HANDLE) -> windows::core::Result<HANDLE> {
    let mut copy = HANDLE::default();
    // SAFETY: source and target are held process handles, and Windows
    // validates the handle value in the source process.
    unsafe { DuplicateHandle(source, value, target, &mut copy, 0, false, DUPLICATE_SAME_ACCESS)? };
    Ok(copy)
}

pub(super) fn active(job: HANDLE) -> windows::core::Result<u32> {
    let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    // SAFETY: the output lives for the call and matches its information class.
    unsafe {
        QueryInformationJobObject(
            Some(job),
            JobObjectBasicAccountingInformation,
            (&raw mut info).cast(),
            size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            None,
        )?;
    }
    Ok(info.ActiveProcesses)
}

/// Keep no extra process for jobs the core already saw out.
pub fn keep_job(job: &Job) -> io::Result<Option<KeptJob>> {
    if active(job.0).is_ok_and(|count| count == 0) {
        return Ok(None);
    }
    let exe = std::env::current_exe()?;
    let system_root = std::env::var_os("SystemRoot").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "SystemRoot is unset"))?;
    let command = || {
        let mut command = Command::new(&exe);
        command.env_clear().env("SystemRoot", &system_root).current_dir(&system_root);
        #[cfg(not(test))]
        command.arg(FLAG);
        #[cfg(test)]
        tests::configure_keeper_child(&mut command);
        command
    };
    KeptJob::start(job, command).map(Some)
}

impl KeptJob {
    #[cfg(test)]
    pub fn with_exit_gate(job: &Job, gate: &std::path::Path) -> Self {
        Self::start(job, || {
            let mut command = Command::new(std::env::current_exe().unwrap());
            tests::configure_keeper_child(&mut command);
            command.env("LUNA_TEST_KEEP_JOB_EXIT_GATE", gate);
            command
        })
        .unwrap()
    }

    #[cfg(test)]
    pub fn receipt_exists(&self) -> bool {
        self.existing_path().is_some_and(|path| path.exists())
    }

    fn path(&self) -> Option<PathBuf> {
        (self.0.len() == 32 && self.0.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| crate::paths::data_dir().join(KEPT_JOBS_DIR).join(&self.0))
    }

    fn existing_path(&self) -> Option<PathBuf> {
        let path = self.path()?;
        let dir = path.parent()?;
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => match std::fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Some(path),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return None,
        }
        Some(crate::paths::data_dir().join(format!("kept-job-{}", self.0)))
    }

    fn start(job: &Job, command: impl Fn() -> Command) -> io::Result<Self> {
        let kept = KeptJob(crate::secret::random_hex(16));
        let path = kept.path().expect("a minted handoff name");
        crate::secret::private_dir(path.parent().expect("a receipt directory"))?;
        let mut receipt = crate::secret::create_private(&path)?;
        #[cfg(test)]
        if let Err(error) = crate::secret::acl::own_for_test(&path) {
            drop(receipt);
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        let start =
            |flags| command().creation_flags(flags).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(receipt.try_clone()?).spawn();
        let mut child = match start(CREATE_NO_WINDOW.0 | CREATE_BREAKAWAY_FROM_JOB.0).or_else(|_| start(CREATE_NO_WINDOW.0)) {
            Ok(child) => child,
            Err(error) => {
                let _ = std::fs::remove_file(path);
                return Err(error);
            }
        };
        let result = (|| {
            let keeper = HANDLE(child.as_raw_handle());
            // SAFETY: this pseudo-handle needs no closing.
            let here = unsafe { GetCurrentProcess() };
            let started = created(keeper)?;
            // SAFETY: a private event, closed on every return by OwnedHandle.
            let event = unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, true, false, windows::core::PCWSTR::null())?.0) };
            let copy = duplicate(here, job.0, keeper)?.0 as usize;
            let release = duplicate(here, HANDLE(event.as_raw_handle()), keeper)?.0 as usize;
            // The duplicate exists before the core drops its own handle.
            // The child cannot write its empty receipt until it reads the
            // value, so the handoff record always comes first.
            write!(receipt, "{} {started} {copy} {release} boot:{}", child.id(), boot_id())?;
            if let Some(logon) = logon_id() {
                write!(receipt, " logon:{logon:x}")?;
            }
            writeln!(receipt)?;
            writeln!(child.stdin.take().expect("piped stdin"), "{copy} {release}")
        })();
        if let Err(error) = result {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(kept)
    }

    pub fn pickup(&self) -> Pickup {
        self.pickup_on(JobSession::current())
    }

    fn pickup_on(&self, current: JobSession) -> Pickup {
        const UNKNOWN: Pickup = Pickup::Unknown { keeper_alive: false };
        let Some(path) = self.existing_path() else { return UNKNOWN };
        let Ok(Some(bytes)) = crate::secret::read_own_private(&path, 128) else { return UNKNOWN };
        let Ok(text) = std::str::from_utf8(&bytes) else { return UNKNOWN };
        let Some((header, receipt)) = text.split_once('\n') else { return UNKNOWN };
        if receipt == EMPTY {
            return Pickup::Empty;
        }
        let Some(header) = Header::parse(header) else { return UNKNOWN };
        if header.session.ended_before(current) {
            return Pickup::Empty;
        }
        match reopen(header) {
            Some((job, release)) => Pickup::Open { job, release },
            None => {
                let keeper_alive = keeper_alive(header);
                // It may have written the receipt and exited during the open.
                if crate::secret::read_own_private(&path, 128)
                    .ok()
                    .flatten()
                    .is_some_and(|latest| latest.strip_prefix(bytes.as_slice()) == Some(EMPTY.as_bytes()))
                {
                    return Pickup::Empty;
                }
                Pickup::Unknown { keeper_alive }
            }
        }
    }

    pub fn discard(self) {
        if let Some(path) = self.existing_path() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[derive(Clone, Copy)]
struct Header {
    pid: u32,
    started: u64,
    value: usize,
    release: usize,
    session: JobSession,
}

impl Header {
    fn parse(header: &str) -> Option<Self> {
        let mut fields = header.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let started = fields.next()?.parse().ok()?;
        let value = fields.next()?.parse().ok()?;
        let release = fields.next()?.parse().ok()?;
        let boot = fields.next().and_then(|s| s.strip_prefix("boot:")).and_then(|s| s.parse().ok());
        let logon = fields.next().and_then(|s| s.strip_prefix("logon:")).and_then(|s| u64::from_str_radix(s, 16).ok());
        (fields.next().is_none() && value != 0 && release != 0).then_some(Self {
            pid,
            started,
            value,
            release,
            session: JobSession { boot, logon },
        })
    }
}

fn open_keeper(header: Header, access: PROCESS_ACCESS_RIGHTS) -> Option<OwnedHandle> {
    // SAFETY: the owner-only handoff names the process the previous core
    // created. Its exact creation time is checked on the same handle used
    // to copy the job and signal the keeper. A reused pid cannot be acted on.
    unsafe {
        let keeper = OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, header.pid).ok()?;
        let pinned = OwnedHandle::from_raw_handle(keeper.0);
        (created(keeper).ok()? == header.started).then_some(pinned)
    }
}

fn keeper_alive(header: Header) -> bool {
    open_keeper(header, PROCESS_ACCESS_RIGHTS::default()).is_some_and(|pinned| {
        // SAFETY: the process handle is open and has SYNCHRONIZE access.
        unsafe { WaitForSingleObject(HANDLE(pinned.as_raw_handle()), 0) == WAIT_TIMEOUT }
    })
}

fn reopen(header: Header) -> Option<(Job, KeeperRelease)> {
    let pinned = open_keeper(header, PROCESS_DUP_HANDLE)?;
    let keeper = HANDLE(pinned.as_raw_handle());
    // SAFETY: the pinned process's identity has been checked. Duplicated
    // handles are owned here before use and Windows validates their types.
    unsafe {
        let here = GetCurrentProcess();
        let event = OwnedHandle::from_raw_handle(duplicate(keeper, HANDLE(header.release as *mut _), here).ok()?.0);
        let copy = OwnedHandle::from_raw_handle(duplicate(keeper, HANDLE(header.value as *mut _), here).ok()?.0);
        let job = HANDLE(copy.as_raw_handle());
        active(job).ok()?;
        SetEvent(HANDLE(event.as_raw_handle())).ok()?;
        std::mem::forget(copy);
        Some((Job(job), KeeperRelease(pinned)))
    }
}

pub fn keeper_from_args() -> bool {
    if std::env::args().nth(1).as_deref() != Some(FLAG) {
        return false;
    }
    keep_until_empty();
    true
}

fn keep_until_empty() {
    let mut line = String::new();
    if io::stdin().lock().take(64).read_line(&mut line).is_err() {
        return;
    }
    let Some((job, release)) = line.trim().split_once(' ') else { return };
    let (Ok(value), Ok(release)) = (job.parse::<usize>(), release.parse::<usize>()) else { return };
    let handle = HANDLE(value as *mut _);
    let release = HANDLE(release as *mut _);
    if handle.is_invalid() || release.is_invalid() {
        return;
    }
    // Membership only shrinks once the old core has stopped its turns.
    // The job's processes can still start children, so only zero is final.
    loop {
        match active(handle) {
            Ok(0) => {
                let _ = io::stderr().lock().write_all(EMPTY.as_bytes());
                break;
            }
            // SAFETY: only the received event handle in this process is
            // waited on. An invalid or signaled handle ends the keeper.
            Ok(_) if unsafe { WaitForSingleObject(release, 1_000) } == WAIT_TIMEOUT => {}
            Ok(_) => break,
            Err(_) => break,
        }
    }
    // Windows closes the handle on process exit, without altering job limits.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::testkit::{idler, Kids};
    use std::time::{Duration, Instant};

    #[test]
    fn keeper_child() {
        if std::env::var_os("LUNA_TEST_KEEP_JOB").is_some() {
            keep_until_empty();
            if std::env::var_os("LUNA_TEST_KEEP_JOB_SLOW_EXIT").is_some() {
                std::thread::sleep(Duration::from_millis(500));
            }
            if let Some(gate) = std::env::var_os("LUNA_TEST_KEEP_JOB_EXIT_GATE") {
                let deadline = Instant::now() + Duration::from_secs(15);
                while !std::path::Path::new(&gate).exists() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }

    pub(super) fn configure_keeper_child(command: &mut Command) {
        command.args(["--exact", "procs::imp::keep::tests::keeper_child", "--nocapture"]).env("LUNA_TEST_KEEP_JOB", "1");
    }

    #[test]
    fn reopens_a_windows_job_after_the_cores_last_handle_closes() {
        let mut kids = Kids(vec![idler(30)]);
        let pid = kids.0[0].id();
        let job = super::super::adopt(pid).unwrap();
        let kept = keep_job(&job).unwrap().unwrap();
        drop(job);
        let kept: KeptJob = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();

        let text = std::fs::read_to_string(kept.path().unwrap()).unwrap();
        let mut header = Header::parse(&text).unwrap();
        header.started += 1;
        assert!(reopen(header).is_none(), "a reused pid must leave the keeper alone");

        let reopened = kept.pickup();
        kept.discard();
        let Pickup::Open { job: reopened, release } = reopened else { panic!("the Windows job should still open") };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !release.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(release.finished());
        let listed = super::super::list(&reopened).unwrap();
        assert!(listed.iter().any(|(read, name)| read.pid == pid && name.eq_ignore_ascii_case("ping.exe")));
        kids.0[0].kill().unwrap();
        kids.0[0].wait().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while active(reopened.0).unwrap() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(active(reopened.0).unwrap(), 0);
        assert!(keep_job(&reopened).unwrap().is_none(), "a job already seen empty needs no keeper");
    }

    #[test]
    fn a_kept_windows_job_leaves_an_empty_receipt_when_its_last_member_exits() {
        let mut kids = Kids(vec![idler(30)]);
        let job = super::super::adopt(kids.0[0].id()).unwrap();
        let kept = keep_job(&job).unwrap().unwrap();
        let path = kept.path().unwrap();
        drop(job);
        kids.0[0].kill().unwrap();
        kids.0[0].wait().unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if std::fs::read_to_string(&path).is_ok_and(|s| s.ends_with(EMPTY)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let reopened = kept.pickup();
        kept.discard();
        assert!(matches!(reopened, Pickup::Empty));
    }

    #[test]
    fn a_missing_windows_job_receipt_leaves_membership_unknown() {
        let kept = KeptJob(crate::secret::random_hex(16));
        assert!(matches!(kept.pickup(), Pickup::Unknown { keeper_alive: false }));
        assert!(matches!(KeptJob("../helpers.json".into()).pickup(), Pickup::Unknown { keeper_alive: false }));
    }

    #[test]
    fn a_slow_windows_keeper_does_not_block_the_job_listing() {
        let kids = Kids(vec![idler(30)]);
        let pid = kids.0[0].id();
        let job = super::super::adopt(pid).unwrap();
        let kept = KeptJob::start(&job, || {
            let mut child = Command::new(std::env::current_exe().unwrap());
            configure_keeper_child(&mut child);
            child.env("LUNA_TEST_KEEP_JOB_SLOW_EXIT", "1");
            child
        })
        .unwrap();
        drop(job);
        let Pickup::Open { job, release } = kept.pickup() else { panic!("the job should open") };
        assert!(!release.finished(), "pickup returned without waiting for the keeper");
        assert!(super::super::list(&job).unwrap().iter().any(|(read, _)| read.pid == pid));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !release.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(release.finished());
        kept.discard();
    }

    #[test]
    fn a_receipt_from_another_windows_boot_proves_the_job_is_empty() {
        let kept = receipt_with("0 1 1 1 boot:0\n");
        assert!(matches!(kept.pickup_on(JobSession::default()), Pickup::Unknown { keeper_alive: false }));
        assert!(matches!(kept.pickup_on(JobSession { boot: Some(0), logon: Some(1) }), Pickup::Unknown { keeper_alive: false }));
        assert!(matches!(kept.pickup_on(JobSession { boot: Some(1), logon: Some(1) }), Pickup::Empty));
        kept.discard();
    }

    #[test]
    fn fast_startup_with_the_same_boot_and_a_new_logon_empties_the_receipt() {
        let session = JobSession::current();
        assert!(session.logon.is_some(), "the primary token exposes its AuthenticationId");
        assert_eq!(session.logon, JobSession::current().logon);
        let kept = receipt_with("0 1 1 1 boot:42 logon:123456789\n");
        assert!(matches!(kept.pickup_on(JobSession { boot: Some(42), logon: Some(0x123456789) }), Pickup::Unknown { keeper_alive: false }));
        assert!(matches!(kept.pickup_on(JobSession { boot: Some(42), logon: None }), Pickup::Unknown { keeper_alive: false }));
        assert!(matches!(kept.pickup_on(JobSession { boot: Some(42), logon: Some(0x12345678a) }), Pickup::Empty));
        kept.discard();
    }

    #[test]
    fn a_failed_job_query_keeps_the_receipt_retryable_while_the_keeper_lives() {
        let kids = Kids(vec![idler(30)]);
        let job = super::super::adopt(kids.0[0].id()).unwrap();
        let kept = keep_job(&job).unwrap().unwrap();
        let path = kept.path().unwrap();
        let original = std::fs::read_to_string(&path).unwrap();
        let mut fields: Vec<_> = original.split_whitespace().collect();
        fields[2] = fields[3]; // The duplicated event cannot be queried as a job.
        std::fs::write(&path, format!("{}\n", fields.join(" "))).unwrap();
        assert!(matches!(kept.pickup(), Pickup::Unknown { keeper_alive: true }));

        std::fs::write(&path, original).unwrap();
        let Pickup::Open { job: copy, release } = kept.pickup() else { panic!("the live keeper can be retried") };
        copy.close_handle();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !release.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(release.finished());
        kept.discard();
    }

    fn receipt_with(text: &str) -> KeptJob {
        let kept = KeptJob(crate::secret::random_hex(16));
        let path = kept.path().unwrap();
        crate::secret::private_dir(path.parent().unwrap()).unwrap();
        let mut receipt = crate::secret::create_private(&path).unwrap();
        crate::secret::acl::own_for_test(&path).unwrap();
        receipt.write_all(text.as_bytes()).unwrap();
        kept
    }
}
