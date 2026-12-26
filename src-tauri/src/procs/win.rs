//! What Windows gives: a Job Object per session that its CLI's children inherit,
//! its members and what the CLI's walk finds without one, each process's counters,
//! windows and name, and ending one.

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenThread, QueryFullProcessImageNameW, ResumeThread, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, THREAD_SUSPEND_RESUME,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};

#[path = "win/keep.rs"]
mod keep;
pub use keep::{keep_job, keeper_from_args, JobSession, KeeperRelease, KeptJob, Pickup, KEPT_JOBS_DIR};

pub struct Job(HANDLE);
// A job handle is a kernel object; any thread may query or close it.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Drop for Job {
    fn drop(&mut self) {
        let_go(self);
        // SAFETY: this Job owns the created or duplicated handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Job {
    /// A fast raw occupancy check for destructive operations. Unknown is occupied.
    pub(crate) fn occupied(&self) -> bool {
        !keep::active(self.0).is_ok_and(|count| count == 0)
    }

    /// Closes another copy without changing the job's limits for its owner.
    pub fn close_handle(self) {
        let handle = self.0;
        std::mem::forget(self);
        // SAFETY: the copy owns the open handle, now closed exactly once.
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}

fn set_limit(job: &Job, flags: JOB_OBJECT_LIMIT) -> windows::core::Result<()> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: the job handle is open for as long as `job` lives, and the
    // struct is the one the class names, of the size passed.
    unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const std::ffi::c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
}

/// Has the OS end everything in the job once its last handle closes, which
/// this process's death does: nothing else holds one, and none is inherited.
pub fn tie(job: &Job, _id: &str) -> bool {
    let tied = set_limit(job, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE);
    if let Err(e) = &tied {
        crate::log::warn("procs", &format!("could not tie a job to the core: {e}"));
    }
    tied.is_ok()
}

/// Undoes `tie`: what is in the job runs on when its handle closes.
pub fn let_go(job: &Job) {
    let _ = set_limit(job, JOB_OBJECT_LIMIT(0));
}

/// What became of the last core's jobs: the OS saw to them as it died.
pub struct LastTies;

impl LastTies {
    /// A tied job was seen out, every one.
    pub fn held(&self, _id: &str) -> bool {
        true
    }

    /// Nothing written down, so nothing looked at to say otherwise now of a
    /// job that was not tied.
    pub fn confirmed(&self, _id: &str) -> bool {
        false
    }
}

pub fn end_last_ties() -> LastTies {
    LastTies
}

/// Needed only where a job goes by what is in the environment (keeper/).
pub fn also_marked(_job: &Job, _var: &str, _value: &str) {}

/// So is this.
pub fn await_environment(_pid: u32) {}

/// And this: a Job Object holds what a chat's CLI starts, whatever it does.
pub fn marked(_job: &Job, _id: &str) {}

/// The job's handle closed as a dying process's is, no `let_go` first.
#[cfg(test)]
pub fn close_as_in_a_death(job: Job) {
    job.close_handle();
}

/// Puts a freshly spawned process into a job of its own. None when Windows
/// refuses — a process already in a job that forbids nesting, say — and
/// the caller falls back to the parent-pid walk.
pub fn adopt(pid: u32) -> Option<Job> {
    // SAFETY: plain Win32 calls on handles this function owns; every
    // handle opened here is closed on every path.
    unsafe {
        let job = match CreateJobObjectW(None, windows::core::PCWSTR::null()) {
            Ok(h) => h,
            Err(e) => {
                crate::log::warn("procs", &format!("CreateJobObject for pid {pid}: {e}"));
                return None;
            }
        };
        let proc_ = match OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) {
            Ok(h) => h,
            Err(e) => {
                crate::log::warn("procs", &format!("OpenProcess {pid} for job: {e}"));
                let _ = CloseHandle(job);
                return None;
            }
        };
        let assigned = AssignProcessToJobObject(job, proc_);
        let _ = CloseHandle(proc_);
        if let Err(e) = assigned {
            crate::log::warn("procs", &format!("AssignProcessToJobObject {pid}: {e}"));
            let _ = CloseHandle(job);
            return None;
        }
        Some(Job(job))
    }
}

/// Puts another process into a job made by `adopt`: a helper's later
/// turns join the job of its first.
pub fn join(job: &Job, pid: u32) -> bool {
    // SAFETY: a process handle opened and closed here; the job handle is
    // the caller's and stays open.
    unsafe {
        let Ok(proc_) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) else { return false };
        let assigned = AssignProcessToJobObject(job.0, proc_);
        let _ = CloseHandle(proc_);
        assigned.is_ok()
    }
}

/// A job for a short run that must leave nothing behind (cli/probe.rs): its
/// every member ends with it, by `end` or by its last handle closing, this
/// process's death included (`untied`: not by that). Unlike a session's
/// `Job`, it is never let go, and nothing in it is spared for having a window.
pub struct KillJob(HANDLE);
// A job handle is a kernel object; any thread may use or close it.
unsafe impl Send for KillJob {}
unsafe impl Sync for KillJob {}

impl KillJob {
    pub fn new() -> windows::core::Result<KillJob> {
        let job = KillJob::untied()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the handle is open, and the struct is the one the class
        // names, of the size passed.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
        }
        Ok(job)
    }

    /// One whose members outlive this process's death, ended only by `end`
    /// or a drop: for a run that must not be cut short when Luna leaves
    /// (claude/models.rs, a CLI that may be saving a renewed token).
    pub fn untied() -> windows::core::Result<KillJob> {
        // SAFETY: a new job handle, owned by the KillJob from here on, which
        // closes it once.
        Ok(KillJob(unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null())? }))
    }

    /// Puts `pid`, created suspended, into the job.
    pub fn assign(&self, pid: u32) -> windows::core::Result<()> {
        // SAFETY: a process handle opened and closed here; the job's is open.
        unsafe {
            let proc_ = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid)?;
            let assigned = AssignProcessToJobObject(self.0, proc_);
            let _ = CloseHandle(proc_);
            assigned
        }
    }

    /// Ends every process in the job.
    pub fn end(&self) {
        // SAFETY: the job handle is open for as long as `self` lives.
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
        }
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        self.end();
        // SAFETY: the handle was returned by CreateJobObjectW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Resumes the primary thread of a freshly suspended child.
pub(crate) fn resume_primary(child: &std::process::Child) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::ChildExt;

    let thread = child.main_thread_handle();
    // SAFETY: the borrowed primary thread handle stays open through the call.
    match unsafe { ResumeThread(HANDLE(thread.as_raw_handle())) } {
        1 => Ok(()),
        u32::MAX => Err(std::io::Error::last_os_error()),
        count => Err(std::io::Error::other(format!("The editor's primary thread had an unexpected suspend count ({count})."))),
    }
}

/// Lets a process created suspended run, once it is in its job: nothing it
/// starts can be born outside. Created so, it has the one thread.
pub fn resume(pid: u32) -> bool {
    let mut resumed = false;
    // SAFETY: a snapshot and thread handles opened and closed here; the
    // entry is a plain stack struct of the size it says.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { return false };
        let mut t = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        if Thread32First(snap, &mut t).is_ok() {
            loop {
                if t.th32OwnerProcessID == pid {
                    if let Ok(h) = OpenThread(THREAD_SUSPEND_RESUME, false, t.th32ThreadID) {
                        resumed |= ResumeThread(h) != u32::MAX;
                        let _ = CloseHandle(h);
                    }
                }
                if Thread32Next(snap, &mut t).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    resumed
}

/// A process held open: its pid is not given to another process while
/// this lives, however soon the process itself ends.
pub struct Pin(Option<HANDLE>);
// SAFETY: a process handle is a kernel object: any thread may ask it or close
// it, and nothing changes it before the drop.
unsafe impl Send for Pin {}
unsafe impl Sync for Pin {}

impl Drop for Pin {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: opened by `pin` and closed once.
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Waits until `child` has exited. Its handle, open until it drops, keeps the
/// pid its own.
pub fn await_exit(child: &mut std::process::Child) {
    let _ = child.wait();
}

/// Pins `pid` while it is still known to be the process meant: taken where
/// something else holds it open (a turn's `Child`), it stays that one's after.
pub fn pin(pid: u32) -> Pin {
    // SAFETY: a handle owned by the `Pin`, closed when it drops.
    Pin(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok())
}

impl Pin {
    pub(super) fn verified(process: super::ProcRead) -> Option<Self> {
        let handle = pin(process.pid);
        let h = handle.0?;
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: the pin owns the handle and the four outputs live through the call.
        unsafe { GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).ok()? };
        (filetime_to_unix_ms(c) == process.started_ms).then_some(handle)
    }

    pub(super) fn could_spawn(&self, birth: u64) -> bool {
        let Some(h) = self.0 else { return false };
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: the pin owns the process handle and the outputs live through the call.
        let times = unsafe { GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) };
        times.is_ok() && filetime_to_unix_ms(c) <= birth && birth <= filetime_to_unix_ms(x)
    }

    /// Only Visual Studio needs its command line checked. The OS returns
    /// a UNICODE_STRING followed by the string in our output buffer.
    pub(super) fn visual_studio_build(&self) -> Option<bool> {
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtQueryInformationProcess(process: HANDLE, class: u32, buffer: *mut std::ffi::c_void, size: u32, used: *mut u32) -> i32;
        }
        const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
        const CAPACITY: usize = 65536 + 2 * size_of::<usize>();
        let mut buf = vec![0usize; CAPACITY / size_of::<usize>()];
        let size = CAPACITY as u32;
        let mut used = 0;
        // SAFETY: this pin owns the process and buf is pointer-aligned and
        // writable for size bytes. Never dereference the returned address.
        let status =
            unsafe { NtQueryInformationProcess(self.0?, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), size, &mut used) };
        if status < 0 || used > size {
            return None;
        }
        let start = buf[1].checked_sub(buf.as_ptr() as usize)?;
        let len = buf[0] & 0xffff;
        if start < 2 * size_of::<usize>() || start.checked_add(len)? > used as usize || (start | len) & 1 != 0 || len == 0 {
            return None;
        }
        // SAFETY: start and len are even byte counts within the initialized buffer.
        let words = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>().add(start / 2), len / 2) };
        let command = String::from_utf16(words).ok()?;
        Some(super::work::visual_studio_batch(&command))
    }

    pub(super) fn gui(&self) -> Option<bool> {
        let file = std::fs::File::open(image(self.0?)?).ok()?;
        super::work::gui_image(file)
    }
}

/// Ends one process, if it is still the one created at `started_ms`: a
/// pid read a moment ago may belong to another process by now.
pub fn end(pid: u32, started_ms: u64) -> bool {
    end_checked(pid, started_ms, None)
}

/// Recheck membership on the same handle being ended: a pid from an earlier
/// snapshot could have been reused before that process's start time was read.
pub(super) fn end_in_job(job: &Job, pid: u32, started_ms: u64) -> bool {
    end_checked(pid, started_ms, Some(job))
}

fn end_checked(pid: u32, started_ms: u64, job: Option<&Job>) -> bool {
    // SAFETY: a process handle opened and closed here; out-params are
    // plain stack structs.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let same = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() && filetime_to_unix_ms(c) == started_ms;
        let member = job.is_none_or(|job| {
            let mut in_job = false.into();
            IsProcessInJob(h, Some(job.0), &mut in_job).is_ok() && in_job.as_bool()
        });
        let ended = same && member && TerminateProcess(h, 1).is_ok();
        let _ = CloseHandle(h);
        ended
    }
}

/// The pids that own a visible top-level window.
pub fn windowed() -> Option<std::collections::HashSet<u32>> {
    visible_owners(false)
}

/// Classic console windows can be attributed to their client process.
/// Keep those windows for cleanup, but never classify a build by them.
pub(super) fn app_windows() -> Option<std::collections::HashSet<u32>> {
    visible_owners(true)
}

fn console_class(class: &str) -> bool {
    matches!(class, "ConsoleWindowClass" | "PseudoConsoleWindow")
}

#[test]
fn console_windows_do_not_identify_applications() {
    assert!(console_class("ConsoleWindowClass"));
    assert!(console_class("PseudoConsoleWindow"));
    assert!(!console_class("Chrome_WidgetWin_1"));
}

fn visible_owners(apps_only: bool) -> Option<std::collections::HashSet<u32>> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    struct Owners {
        apps_only: bool,
        pids: std::collections::HashSet<u32>,
    }
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> windows::core::BOOL {
        // SAFETY: `out` is the set passed below, alive for the whole
        // synchronous enumeration.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let owners = &mut *(out.0 as *mut Owners);
                if owners.apps_only {
                    let mut class = [0; 256];
                    let n = GetClassNameW(hwnd, &mut class);
                    if n <= 0 || console_class(&String::from_utf16_lossy(&class[..n as usize])) {
                        return windows::core::BOOL(1);
                    }
                }
                let mut pid = 0u32;
                if GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0 {
                    return windows::core::BOOL(0);
                }
                owners.pids.insert(pid);
            }
        }
        windows::core::BOOL(1)
    }
    let mut out = Owners { apps_only, pids: Default::default() };
    // SAFETY: the callback only writes into `out`, which outlives the call.
    unsafe {
        EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize)).ok()?;
    }
    Some(out.pids)
}

/// (pid, parent pid) of every process now.
pub fn parents() -> Option<Vec<(u32, u32)>> {
    let mut edges = Vec::new();
    // SAFETY: the snapshot is closed here and the stack entry is sized before use.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let listed = if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                edges.push((e.th32ProcessID, e.th32ParentProcessID));
                if let Err(err) = Process32NextW(snap, &mut e) {
                    break err.code() == windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0);
                }
            }
        } else {
            false
        };
        let _ = CloseHandle(snap);
        listed.then_some(edges)
    }
}

/// Every pid in the job right now, the CLI itself included; None when Windows
/// will not say.
fn members(job: &Job) -> Option<Vec<u32>> {
    let mut cap: usize = 256;
    loop {
        // Header (two u32) followed by `cap` usize pids: usizes, for the
        // struct's alignment.
        let bytes = size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() + cap * size_of::<usize>();
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: the buffer is at least a header long, aligned for it, and
        // outlives the call; the header is read only after the call filled it.
        let (ok, assigned, listed) = unsafe {
            let r = QueryInformationJobObject(Some(job.0), JobObjectBasicProcessIdList, buf.as_mut_ptr() as *mut _, bytes as u32, None);
            let head = &*(buf.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST);
            (r.is_ok(), head.NumberOfAssignedProcesses as usize, head.NumberOfProcessIdsInList as usize)
        };
        if ok {
            // SAFETY: `listed` pids follow the two header words; the list
            // is laid out as the struct's flexible array.
            let pids = unsafe {
                let first = (buf.as_ptr() as *const u32).add(2) as *const usize;
                (0..listed.min(cap)).map(|i| *first.add(i) as u32).collect()
            };
            return Some(pids);
        }
        // ERROR_MORE_DATA: the header still says how many there are.
        if assigned > cap && cap < 1 << 16 {
            cap = assigned + 64;
            continue;
        }
        return None;
    }
}

/// What the job holds now, each process read and named; None when the job
/// will not list. One gone between the list and the read is left out.
pub fn list(job: &Job) -> Option<Vec<(super::ProcRead, String)>> {
    Some(named(members(job)?))
}

/// Ending a job needs every live member's identity to apply the window
/// policy. A missing name can be reported by PID.
pub(super) fn list_for_exit(job: &Job, cli: u32) -> Option<Vec<(super::ProcRead, String)>> {
    let mut all = Vec::new();
    for pid in members(job)?.into_iter().filter(|pid| *pid != cli) {
        match read_process(pid, true) {
            Some((process, name)) => all.push((process, name.unwrap_or_else(|| format!("pid {pid}")))),
            None if confirmed_exit(pid) || !members(job)?.contains(&pid) => {}
            None => return None,
        }
    }
    Some(all)
}

/// `list` for a CLI that could not be put in a job: the processes below it by
/// parent links.
pub fn list_below(root: u32) -> Option<Vec<(super::ProcRead, String)>> {
    Some(named(descendants(root, &parents()?)))
}

/// Each pid read and named through a handle of its own. The activity read
/// lists every session's job every few seconds, and a snapshot of every
/// process on the machine (`names`) for the two or three in it was most of
/// what that cost; it is taken only for one whose image name would not read.
fn named(pids: Vec<u32>) -> Vec<(super::ProcRead, String)> {
    let reads: Vec<(super::ProcRead, Option<String>)> = pids.into_iter().filter_map(read_named).collect();
    let unnamed: Vec<u32> = reads.iter().filter(|(_, name)| name.is_none()).map(|(r, _)| r.pid).collect();
    let names = if unnamed.is_empty() { Vec::new() } else { names(&unnamed) };
    reads
        .into_iter()
        .filter_map(|(r, name)| Some((r, name.or_else(|| names.iter().find(|(p, _)| *p == r.pid).map(|(_, n)| n.clone()))?)))
        .collect()
}

/// `read`, with the process's image file name (its last path component) when
/// that reads too.
fn read_named(pid: u32) -> Option<(super::ProcRead, Option<String>)> {
    read_process(pid, false)
}

fn read_process(pid: u32, live_only: bool) -> Option<(super::ProcRead, Option<String>)> {
    // SAFETY: a process handle opened and closed here; out-params are plain
    // stack structs, and the name's buffer and length go as a pair.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let times = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u);
        let mut code = 0;
        let exited = live_only && GetExitCodeProcess(h, &mut code).is_ok() && code != 259;
        let image = image(h);
        let _ = CloseHandle(h);
        times.ok()?;
        if exited {
            return None;
        }
        let name = image.and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()));
        Some((super::ProcRead { pid, started_ms: filetime_to_unix_ms(c) }, name.filter(|n| !n.is_empty())))
    }
}

fn image(h: HANDLE) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut buf = vec![0u16; 1024];
    loop {
        let mut len = buf.len() as u32;
        // SAFETY: the caller holds the process open and len gives the buffer size in WCHARs.
        let result = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len) };
        match result {
            Ok(()) => return Some(std::ffi::OsString::from_wide(&buf[..len as usize]).into()),
            Err(e)
                if buf.len() < 32768
                    && e.code() == windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER.0) =>
            {
                buf.resize(buf.len() * 2, 0)
            }
            Err(_) => return None,
        }
    }
}

/// Only a missing pid or an explicit exit code proves a failed read was
/// a process that went away. Access denied and other failures stay unknown.
fn confirmed_exit(pid: u32) -> bool {
    // SAFETY: the handle is closed once and code lives through the query.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut code = 0;
                let exited = GetExitCodeProcess(h, &mut code).is_ok() && code != 259;
                let _ = CloseHandle(h);
                exited
            }
            Err(e) => e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
        }
    }
}

/// A fallback read shares the same parent snapshot as GUI classification.
/// An unreadable identity makes the walk uncertain, never empty.
pub(super) fn walk(root: u32, edges: &[(u32, u32)]) -> Option<Vec<(super::ProcRead, String)>> {
    let mut all = Vec::new();
    for pid in descendants(root, edges).into_iter().skip(1) {
        match read_process(pid, true) {
            Some((p, name)) => all.push((p, name.unwrap_or_else(|| format!("pid {pid}")))),
            None if confirmed_exit(pid) => {}
            None => return None,
        }
    }
    Some(all)
}

fn descendants(root: u32, edges: &[(u32, u32)]) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        for (pid, ppid) in edges {
            if *ppid == parent && !out.contains(pid) {
                out.push(*pid);
            }
        }
        i += 1;
    }
    out
}

fn filetime_100ns(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// 100ns intervals since 1601 → unix milliseconds.
fn filetime_to_unix_ms(ft: FILETIME) -> u64 {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    filetime_100ns(ft).saturating_sub(EPOCH_DIFF) / 10_000
}

/// When one process was created, if it can be opened.
pub fn read(pid: u32) -> Option<super::ProcRead> {
    // SAFETY: a process handle opened and closed here; out-params are
    // plain stack structs.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let times = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u);
        let _ = CloseHandle(h);
        times.ok()?;
        Some(super::ProcRead { pid, started_ms: filetime_to_unix_ms(c) })
    }
}

/// When process `pid` was created, epoch ms (`end` goes by the same); None
/// for one that cannot be opened. A pid that has exited may still open while
/// a handle to it is held, so `alive` decides.
pub fn started_of(pid: u32) -> Option<u64> {
    read(pid).filter(|_| alive(pid)).map(|r| r.started_ms)
}

/// Whether the process created at `started_ms` (`started_of`) has exited or its
/// pid is another's. Only on the system's word: no process of the pid at all
/// (`ERROR_INVALID_PARAMETER`), one created at another time, or its own exit
/// code. A look that fails otherwise (access denied, out of handles) is no exit.
pub fn gone(pid: u32, started_ms: u64) -> bool {
    // The exit code a process reads as while it runs.
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: a process handle opened and closed here; out-params are
    // plain stack structs.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                let created = GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok().then(|| filetime_to_unix_ms(c));
                let mut code = 0u32;
                let exited = GetExitCodeProcess(h, &mut code).is_ok() && code != STILL_ACTIVE;
                let _ = CloseHandle(h);
                match created {
                    Some(created) => created != started_ms || exited,
                    None => false,
                }
            }
            Err(e) => e.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
        }
    }
}

/// Whether a process of this pid is running now.
pub fn alive(pid: u32) -> bool {
    // The exit code a process reads as while it runs.
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: a process handle opened and closed here.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let mut code = 0u32;
                let got = GetExitCodeProcess(h, &mut code);
                let _ = CloseHandle(h);
                got.is_err() || code == STILL_ACTIVE
            }
            // One that may not be opened is still there.
            Err(e) => e.code() == windows::core::HRESULT::from_win32(ERROR_ACCESS_DENIED.0),
        }
    }
}

/// Executable names by pid, from one snapshot of every process.
fn names(pids: &[u32]) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    // SAFETY: the snapshot is closed here and the stack entry is sized before use.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                if pids.contains(&e.th32ProcessID) {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    out.push((e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process named through its own handle is named as the snapshot of
    /// every process names it, and one gone is left out.
    #[test]
    fn a_pid_is_named_as_the_snapshot_names_it() {
        let kids = crate::procs::testkit::Kids(vec![crate::procs::testkit::idler(30)]);
        let pids = vec![std::process::id(), kids.0[0].id()];
        let by_handle = named(pids.clone());
        assert_eq!(by_handle.len(), 2, "{by_handle:?}");
        for (r, name) in &by_handle {
            let snap = names(&[r.pid]);
            assert_eq!(snap.first().map(|(_, n)| n), Some(name), "pid {}", r.pid);
            assert_eq!(Some(r.started_ms), read(r.pid).map(|r| r.started_ms));
        }
        assert!(by_handle[1].1.to_ascii_lowercase().starts_with("ping"), "{by_handle:?}");
        // No process has pid 0 to open: it is not listed.
        assert!(named(vec![0]).is_empty());
    }
}
