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
use windows::Win32::Foundation::{CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    JobObjectBasicAccountingInformation, QueryInformationJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetProcessTimes, OpenProcess, SetEvent, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB,
    CREATE_NO_WINDOW, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

const FLAG: &str = "--keep-job";
const EMPTY: &str = "empty\n";

/// The name of an owner-only handoff file. The keeper inherits its open
/// output, so its command line needs neither a path nor a job identity.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct KeptJob(String);

pub enum Pickup {
    Open { job: Job, released: bool },
    Empty,
    Unknown,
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

fn active(job: HANDLE) -> windows::core::Result<u32> {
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
    let command = || {
        let mut command = Command::new(&exe);
        #[cfg(not(test))]
        command.arg(FLAG);
        #[cfg(test)]
        tests::configure_keeper_child(&mut command);
        command
    };
    KeptJob::start(job, command).map(Some)
}

impl KeptJob {
    fn path(&self) -> Option<PathBuf> {
        (self.0.len() == 32 && self.0.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| crate::paths::data_dir().join(format!("kept-job-{}", self.0)))
    }

    fn start(job: &Job, command: impl Fn() -> Command) -> io::Result<Self> {
        let kept = KeptJob(crate::secret::random_hex(16));
        let path = kept.path().expect("a minted handoff name");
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
            writeln!(receipt, "{} {started} {copy} {release}", child.id())?;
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
        let Some(path) = self.path() else { return Pickup::Unknown };
        let Ok(Some(bytes)) = crate::secret::read_own_private(&path, 128) else { return Pickup::Unknown };
        let Ok(text) = std::str::from_utf8(&bytes) else { return Pickup::Unknown };
        let Some((header, receipt)) = text.split_once('\n') else { return Pickup::Unknown };
        if receipt == EMPTY {
            return Pickup::Empty;
        }
        match reopen(header) {
            Some((job, released)) => Pickup::Open { job, released },
            None => {
                // It may have written the receipt and exited during the open.
                if crate::secret::read_own_private(&path, 128)
                    .ok()
                    .flatten()
                    .is_some_and(|latest| latest.strip_prefix(bytes.as_slice()) == Some(EMPTY.as_bytes()))
                {
                    return Pickup::Empty;
                }
                Pickup::Unknown
            }
        }
    }

    pub fn discard(self) {
        if let Some(path) = self.path() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn reopen(header: &str) -> Option<(Job, bool)> {
    let mut fields = header.split_whitespace();
    let pid = fields.next()?.parse().ok()?;
    let started = fields.next()?.parse::<u64>().ok()?;
    let value = fields.next()?.parse::<usize>().ok()?;
    let release = fields.next()?.parse::<usize>().ok()?;
    if fields.next().is_some() || value == 0 || release == 0 {
        return None;
    }
    // SAFETY: the owner-only handoff names the process the previous core
    // created. Its exact creation time is checked on the same handle used
    // to copy the job and signal the keeper. A reused pid cannot be acted on.
    unsafe {
        let keeper = OpenProcess(PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).ok()?;
        let copy = (|| {
            if created(keeper).ok()? != started {
                return None;
            }
            let here = GetCurrentProcess();
            let event = OwnedHandle::from_raw_handle(duplicate(keeper, HANDLE(release as *mut _), here).ok()?.0);
            let copy = OwnedHandle::from_raw_handle(duplicate(keeper, HANDLE(value as *mut _), here).ok()?.0);
            let job = HANDLE(copy.as_raw_handle());
            active(job).ok()?;
            SetEvent(HANDLE(event.as_raw_handle())).ok()?;
            // A tie depends on having the last handle. If the keeper takes
            // longer to leave, the new core can still list the job.
            let released = WaitForSingleObject(keeper, 2_000) == WAIT_OBJECT_0;
            std::mem::forget(copy);
            Some((Job(job), released))
        })();
        let _ = CloseHandle(keeper);
        copy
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
        let mut header = text.split_whitespace();
        let pid_field = header.next().unwrap();
        let started = header.next().unwrap().parse::<u64>().unwrap();
        let other = format!("{pid_field} {} {}", started + 1, header.collect::<Vec<_>>().join(" "));
        assert!(reopen(&other).is_none(), "a reused pid must leave the keeper alone");

        let reopened = kept.pickup();
        kept.discard();
        let Pickup::Open { job: reopened, released: true } = reopened else { panic!("the Windows job should still open") };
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
        assert!(matches!(kept.pickup(), Pickup::Unknown));
        assert!(matches!(KeptJob("../helpers.json".into()).pickup(), Pickup::Unknown));
    }
}
