//! Why Luna stopped, for the log.
//!
//! A run can end four ways, and each leaves a different trace here:
//! - Luna leaves on its own (tray Quit, an update, the end of the Windows
//!   session, shut-down-when-done): the call site names the reason and
//!   `exiting` writes it down before the process goes.
//! - Something kills the process from outside (Task Manager, taskkill,
//!   Stop-Process, a game's anti-cheat): nothing runs inside Luna to say so.
//!   A watcher — this same exe started as `--watch-exit <pid>`, outside the
//!   sessions' jobs and consoles — holds a handle on Luna and logs the exit
//!   code, which tells a kill from a crash, and whether Task Manager was open.
//! - It crashes: a panic is logged by its hook (log.rs); a native crash or an
//!   abort shows in the watcher's line as an NTSTATUS code.
//! - The machine goes down under it (power loss, a BSOD, a hard reset), or the
//!   watcher dies with it (Task Manager's "End process tree"): nothing is left
//!   running to see it. For that a small file beside the log carries the run's
//!   pid, its last sign of life and the last time its event loop answered; the
//!   next start reads it and, when the run never said goodbye, says what it
//!   knows — including that Windows has booted since, or that the window had
//!   been frozen for a while before the end, which is when people kill it.
//!
//! The heartbeat thread that keeps that file fresh also logs the window's
//! event loop going quiet and coming back, sleeps of the machine, and its own
//! being held up, so a hang or a suspend sits in the log next to whatever
//! ended the run (`Heart`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(10);
/// The event loop not running a ping for this long is a hang worth a line.
const HUNG_MS: u64 = 30_000;
/// The heartbeat coming this much later than its tick is worth one too.
const HELD_MS: u64 = 20_000;
/// The machine asleep for this long between two ticks is worth a line.
const ASLEEP_MS: u64 = 60_000;

#[derive(Serialize, Deserialize, Clone, Default)]
struct Run {
    pid: u32,
    started: u64,
    /// Last tick of the heartbeat thread, which runs whatever the UI does.
    alive: u64,
    /// Last time the event loop ran a ping.
    answered: u64,
    /// Set by `exiting`; a run that ends without it was ended from outside.
    exit: Option<String>,
    /// The last panic the run's hook saw (`note_panic`), for the crash screen
    /// the next start shows.
    #[serde(default)]
    panic: Option<String>,
    /// How the watcher saw the process end, when it did not say why itself.
    #[serde(default)]
    ended: Option<String>,
}

/// The run's record and the one thread that writes it to its file
/// (`write_out`), always as it is by then: an older one can never replace a
/// newer. The lock is held for a change alone, never for a write, so a way
/// out waits for a drive that does not answer only as long as it chooses to
/// (`written`).
struct Keeper {
    record: Mutex<Option<Record>>,
    moved: Condvar,
}

struct Record {
    run: Run,
    /// How many times it has changed, and how many of those are written.
    changes: u64,
    written: u64,
    /// Why the last write failed, if it did.
    failed: Option<String>,
}

impl Record {
    /// Changes the record; the change's number, for `Keeper::written`.
    fn change(&mut self, how: impl FnOnce(&mut Run)) -> u64 {
        how(&mut self.run);
        self.changes += 1;
        self.changes
    }
}

impl Keeper {
    const fn new() -> Keeper {
        Keeper { record: Mutex::new(None), moved: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Record>> {
        self.record.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Has the record written, and waits for `change` of it to be, `within`
    /// at most. Why it is not, where it is not.
    fn written(&self, change: Option<u64>, within: Duration) -> Result<(), String> {
        let Some(change) = change else { return Ok(()) };
        self.moved.notify_all();
        let not_yet = |r: &mut Option<Record>| r.as_ref().is_some_and(|r| r.written < change);
        let (mut record, waited) = self.moved.wait_timeout_while(self.lock(), within, not_yet).unwrap_or_else(|e| e.into_inner());
        if waited.timed_out() && not_yet(&mut record) {
            return Err(format!("the drive did not answer within {within:?}"));
        }
        record.as_ref().and_then(|r| r.failed.clone()).map_or(Ok(()), Err)
    }

    /// The writer's thread, for the life of the process.
    fn write_out(&self, write: impl Fn(&Run) -> std::io::Result<()>) {
        loop {
            let nothing_new = |r: &mut Option<Record>| r.as_ref().is_none_or(|r| r.written == r.changes);
            let record = self.moved.wait_while(self.lock(), nothing_new).unwrap_or_else(|e| e.into_inner());
            let Some((run, change)) = record.as_ref().map(|r| (r.run.clone(), r.changes)) else { continue };
            drop(record);
            let failed = write(&run).err().map(|e| e.to_string());
            if let Some(record) = self.lock().as_mut() {
                (record.written, record.failed) = (change, failed);
            }
            self.moved.notify_all();
        }
    }
}

static RUN: Keeper = Keeper::new();

/// How long a way out may wait, all in all: for the run's record, for the log
/// (log.rs `flush`), and at the end of the Windows session for the window's
/// writers as well (sysmenu.rs).
const WAY_OUT: Duration = Duration::from_secs(2);
/// What each wait gets once that is over: a drive that answers needs no more.
const AT_LEAST: Duration = Duration::from_millis(50);
/// When it is over, by the clock, for as long as a way out is noted: from
/// `mark_exit` on, until it is taken back. Changed with `NOTED`.
static OVER: Mutex<Option<Instant>> = Mutex::new(None);

/// When the waits begun now are over: with the way out's, or, where none is
/// noted, in `WAY_OUT` from now, so that a panic that was caught takes nothing
/// from what comes after it.
pub(crate) fn deadline() -> Instant {
    let over = *OVER.lock().unwrap_or_else(|e| e.into_inner());
    over.unwrap_or_else(|| Instant::now() + WAY_OUT)
}

/// How long one wait may take that shares the limit `until` with others.
pub(crate) fn left(until: Instant) -> Duration {
    left_at(until, Instant::now())
}

fn left_at(until: Instant, now: Instant) -> Duration {
    until.saturating_duration_since(now).max(AT_LEAST)
}

/// The token of the reason noted (`mark_exit`), 0 for none. Changed only under
/// `RUN`'s lock, with the record it stands for.
static NOTED: AtomicU64 = AtomicU64::new(0);
/// The next `Noted`'s token.
static NEXT_NOTE: AtomicU64 = AtomicU64::new(1);
static SHUTDOWN_WRITE_WARNED: AtomicBool = AtomicBool::new(false);
/// This process is the core (coreproc.rs), not the window: its record, its
/// watcher's line and its report of the previous run are its own.
static CORE: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_core() -> bool {
    CORE.load(Ordering::Relaxed)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn clock(ms: u64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64)
        .ok()
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "?".into())
}

fn marker() -> PathBuf {
    crate::log::path().with_extension(if is_core() { "core.run" } else { "run" })
}

fn read() -> Option<Run> {
    serde_json::from_str(&std::fs::read_to_string(marker()).ok()?).ok()
}

/// Through a temporary file: a kill mid-write must not leave half a file for
/// the next start to misread.
fn save(run: &Run) -> std::io::Result<()> {
    save_at(run, &marker())
}

fn save_at(run: &Run, path: &std::path::Path) -> std::io::Result<()> {
    let json = serde_json::to_vec(run)?;
    crate::secret::write_private(path, &json)
}

/// When this boot of the machine began, to tell "Luna was killed" from "the
/// PC went down under it".
fn booted_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        // SAFETY: no arguments, no state.
        let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
        Some(now_ms().saturating_sub(up))
    }
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/uptime").ok()?;
        let up: f64 = s.split_whitespace().next()?.parse().ok()?;
        Some(now_ms().saturating_sub((up * 1000.0) as u64))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Runs a closure on the window's event loop; false, or the closure dropped
/// without a run, once there is no loop to run it. The heartbeat pings the
/// loop through it.
pub type Ping = Box<dyn Fn(Box<dyn FnOnce() + Send>) -> bool + Send>;

/// Reports the previous run if it ended without saying why, then starts
/// keeping this one's record, its watcher and its heartbeat. A second launch
/// must not take over the running one's record: either window calls this
/// only past the single-instance claim (lib.rs `run`), which ends a launch
/// that only brings the running Luna up.
pub fn start(ping: Ping) {
    // A scripted test build may run beside another Luna from the same folder.
    if dev_beside() {
        return;
    }
    begin(Some(ping));
}

/// A scripted test build (`LUNA_DEV_TOKEN`, `scripts/test-build.ps1
/// -DevCaller`) that runs beside the Luna a person uses: no single-instance
/// claim (desktop/single.rs) and no run record of its own. The test build
/// alone: in any other build the variable changes neither, so two windows
/// can never write one chat list.
pub(crate) fn dev_beside() -> bool {
    cfg!(luna_test) && std::env::var_os("LUNA_DEV_TOKEN").is_some()
}

/// The same for the core, which has no event loop to ping: its heartbeat is
/// all there is to its liveness. Only one core runs per data dir (coreproc.rs), so
/// its record is never another's.
pub fn start_core() {
    CORE.store(true, Ordering::Relaxed);
    begin(None);
}

fn begin(ping: Option<Ping>) {
    find_previous();
    if let Some(prev) = read() {
        if prev.exit.is_none() && prev.pid != std::process::id() {
            crate::log::warn("app", &describe_unannounced(&prev, booted_ms()));
        }
    }
    let now = now_ms();
    let run = Run { pid: std::process::id(), started: now, alive: now, answered: now, ..Run::default() };
    let _ = save(&run);
    *RUN.lock() = Some(Record { run, changes: 0, written: 0, failed: None });
    std::thread::spawn(|| RUN.write_out(save));

    // Off the caller's thread, which for the window is the event loop: std
    // starts one process at a time, and one starting slowly — the core's
    // fresh copy of the exe, held up by the virus scanner — would hold the
    // window still behind it.
    std::thread::spawn(|| {
        watcher::spawn();
    });
    std::thread::spawn(move || heartbeat(ping));
}

/// How the run before this one ended, when it did not say why itself: what
/// the native window's crash screen shows (`previous_crash`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Crash {
    /// A panic's text and place, how the watcher saw the process end, or what
    /// the record knows of it.
    pub reason: String,
    /// When it was last alive, on the wall clock.
    pub at: String,
    /// Where the log is.
    pub log: String,
}

/// What the crash screen says of a run that ended without closing itself: the
/// panic its hook saw and how the watcher saw it end, else what the record
/// itself knows (`said`).
fn crash_reason(prev: &Run, said: String) -> String {
    let seen: Vec<String> = [prev.panic.as_ref().map(|p| format!("a panic: {p}")), prev.ended.clone()].into_iter().flatten().collect();
    if seen.is_empty() {
        said
    } else {
        seen.join("; ")
    }
}

static PREVIOUS: std::sync::OnceLock<Option<Crash>> = std::sync::OnceLock::new();

/// Reads the record of the run before this one, once, and keeps what the
/// crash screen says of it if it ended without closing itself. Called before
/// the window opens, which asks for it as it comes up: `begin` rewrites the
/// record for this run, and runs only once the window is open.
pub fn find_previous() {
    PREVIOUS.get_or_init(|| {
        if dev_beside() || is_core() {
            return None;
        }
        let prev = read().filter(|p| p.exit.is_none() && p.pid != std::process::id())?;
        let said = describe_unannounced(&prev, booted_ms());
        Some(Crash { reason: crash_reason(&prev, said), at: clock(prev.alive), log: crate::log::path().to_string_lossy().into_owned() })
    });
}

/// The run before this one, if it ended without closing itself.
pub fn previous_crash() -> Option<Crash> {
    PREVIOUS.get().cloned().flatten()
}

/// A panic's text, kept in the run's record for the next start to show. The
/// panic hook calls it, from whichever thread panicked: the record's lock is
/// only tried, so a panic that struck while it was held cannot wait on itself.
/// Waits for it to be written until `until`.
pub fn note_panic(text: &str, until: Instant) {
    let change = {
        let Ok(mut guard) = RUN.record.try_lock() else { return };
        guard.as_mut().map(|record| record.change(|run| run.panic = Some(text.chars().take(600).collect())))
    };
    let _ = RUN.written(change, left(until));
}

fn describe_unannounced(prev: &Run, booted: Option<u64>) -> String {
    let mut s = format!(
        "the previous {}run (pid {}, started {}) ended without closing itself; last alive {}",
        if is_core() { "core " } else { "" },
        prev.pid,
        clock(prev.started),
        clock(prev.alive)
    );
    let frozen = prev.alive.saturating_sub(prev.answered);
    if frozen >= HUNG_MS {
        s.push_str(&format!(", its window frozen since {} ({}s before)", clock(prev.answered), frozen / 1000));
    }
    if booted.is_some_and(|b| b > prev.alive) {
        s.push_str("; the system booted again after its last heartbeat");
    } else {
        s.push_str("; see the watcher's line for how it ended, or if there is none the watcher went with it (\"End process tree\")");
    }
    s
}

/// The clocks as a beat reads them.
#[derive(Clone, Copy)]
struct Now {
    /// Goes forward only, and not while the machine sleeps: every age is
    /// measured on it.
    awake: u64,
    /// How long the machine has slept since it booted.
    slept: u64,
    /// For the record and what a person reads. It may be set either way.
    wall: u64,
}

impl Now {
    fn read() -> Now {
        Now { awake: crate::diagnostics::awake_ms(), slept: crate::diagnostics::sleep_gap_ms(), wall: now_ms() }
    }
}

/// When the loop ran a ping, on the awake clock; None where the ping was
/// dropped without a run, there being no loop any more.
type Reply = std::sync::Arc<std::sync::OnceLock<Option<u64>>>;

/// The loop's end of a ping.
struct Pinged(Reply);

impl Pinged {
    fn answer(self) {
        let _ = self.0.set(Some(crate::diagnostics::awake_ms()));
    }
}

impl Drop for Pinged {
    fn drop(&mut self) {
        let _ = self.0.set(None);
    }
}

/// What the heartbeat knows from one beat to the next. It says that the event
/// loop is quiet only by a ping of its own that the loop has not run, and by
/// that ping's age; its own beats coming late are a line of their own, in the
/// core, which has no loop, as in the window.
struct Heart {
    last: Now,
    /// The one ping in flight: a stuck loop must not pile them up. When it
    /// was sent, on the awake clock.
    ping: Option<(u64, Reply)>,
    /// The ping in flight has been said to be unanswered.
    hung: bool,
    /// The loop is gone, with nothing more to ask.
    over: bool,
}

impl Heart {
    fn new(now: Now) -> Heart {
        Heart { last: now, ping: None, hung: false, over: false }
    }

    /// One beat: says what there is to say with `log`, and pings the loop.
    /// For how long the loop has not answered, 0 where nothing says it does not.
    fn beat(&mut self, now: Now, ping: Option<&Ping>, log: &mut dyn FnMut(&str, String)) -> u64 {
        let last = std::mem::replace(&mut self.last, now);
        let slept = now.slept.saturating_sub(last.slept);
        if slept >= ASLEEP_MS {
            log("WARN", format!("woke after {}s asleep (last alive before it at {})", slept / 1000, clock(last.wall)));
        }
        let late = now.awake.saturating_sub(last.awake).saturating_sub(TICK.as_millis() as u64);
        let held = late >= HELD_MS;
        if held {
            log("WARN", format!("the heartbeat itself was held up for {}s", late / 1000));
        }

        let mut quiet = 0;
        if let Some((sent, reply)) = &self.ping {
            match reply.get() {
                Some(answered) => {
                    if let Some(at) = answered.filter(|_| self.hung) {
                        log("INFO", format!("the event loop answers again, after {}s", at.saturating_sub(*sent) / 1000));
                    }
                    self.over = answered.is_none();
                    self.hung = false;
                    self.ping = None;
                }
                None => {
                    quiet = now.awake.saturating_sub(*sent);
                    if quiet >= HUNG_MS && !self.hung {
                        if held {
                            // Whatever held this thread may have held the loop
                            // as well, and it has not had its turn since: no
                            // word on it yet, nor an age in the record that the
                            // next start would call frozen.
                            quiet = HUNG_MS - 1;
                        } else {
                            log("WARN", format!("the event loop has not answered for {}s", quiet / 1000));
                            self.hung = true;
                        }
                    }
                }
            }
        }
        if let Some(ping) = ping.filter(|_| self.ping.is_none() && !self.over) {
            let reply = Reply::default();
            let pinged = Pinged(reply.clone());
            // A loop that is gone drops it, which the next beat reads.
            let _ = ping(Box::new(move || pinged.answer()));
            self.ping = Some((now.awake, reply));
        }
        quiet
    }
}

fn heartbeat(ping: Option<Ping>) {
    let mut heart = Heart::new(Now::read());
    loop {
        std::thread::sleep(TICK);
        let now = Now::read();
        let quiet = heart.beat(now, ping.as_ref(), &mut |level, line| crate::log::write(level, "app", &line));
        if let Some(record) = RUN.lock().as_mut() {
            record.change(|run| {
                run.alive = now.wall;
                run.answered = now.wall.saturating_sub(quiet);
            });
        }
        RUN.moved.notify_all();
    }
}

/// The reason a way out noted (`exiting`): only the way out holding it takes
/// it back (`take_back_exit`), so a way out that failed never clears the
/// reason another one gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Noted(u64);

/// Logs why Luna is about to leave and marks the run as ended on purpose.
/// The first reason wins: Quit also passes through the generic exit event.
/// Some when this call's reason is the one noted.
///
/// Back once the record is written, or the time a way out has for it ran out
/// (`WAY_OUT`). The log is not waited for: whoever may be ended right after
/// this flushes it, and every other way out does at its end.
pub fn exiting(reason: &str) -> Option<Noted> {
    exiting_since(reason, Instant::now())
}

/// `exiting` for a way out begun at `began`, which has waited since.
pub(crate) fn exiting_since(reason: &str, began: Instant) -> Option<Noted> {
    let noted = mark_exit(reason, began)?;
    exit_written();
    Some(noted)
}

/// `exiting` without the wait, for a way out with more to do first: the record
/// is on its way to its file meanwhile, and `exit_written` waits for it. So a
/// Quit's window and its core wait for a drive at the same time, not in turn.
pub(crate) fn mark_exit(reason: &str, began: Instant) -> Option<Noted> {
    let token = NEXT_NOTE.fetch_add(1, Ordering::SeqCst);
    {
        let mut guard = RUN.lock();
        if NOTED.compare_exchange(0, token, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return None;
        }
        *OVER.lock().unwrap_or_else(|e| e.into_inner()) = Some(began + WAY_OUT);
        if let Some(record) = guard.as_mut() {
            record.change(|run| {
                run.exit = Some(reason.to_string());
                run.alive = now_ms();
            });
        }
    }
    RUN.moved.notify_all();
    crate::log::info("app", &format!("exiting: {reason}"));
    Some(Noted(token))
}

/// Waits for the run's record as it is by now to be in its file, for as long
/// as there is (`deadline`), and says once where it is not.
pub(crate) fn exit_written() {
    let change = RUN.lock().as_ref().map(|record| record.changes);
    if let Err(why) = RUN.written(change, left(deadline())) {
        if !SHUTDOWN_WRITE_WARNED.swap(true, Ordering::Relaxed) {
            crate::log::warn("app", &format!("could not write the shutdown marker: {why}"));
        }
    }
}

/// Said before an update's installer starts, which on success ends the
/// process at once: `reason` noted (`exiting`), a model ask given its time,
/// the log flushed. Some when `reason` is the one noted, for only the install
/// that said it to take it back (`take_back_exit`).
pub fn exit_for_install(reason: &str) -> Option<Noted> {
    let noted = exiting(reason);
    // On Windows the install ends the process with exit(0), past the
    // event loop's end where Luna's other ways out wait for it.
    #[cfg(windows)]
    crate::claude::models::wait_for_asks_before_install();
    crate::log::flush();
    noted
}

/// Takes back the reason `noted` stands for: the way out that gave it did
/// not happen (an install that failed, a power-off called off). Nothing
/// when another way out's reason is the one noted. Waited for as the reason
/// was, with a time of its own: left in the file, the reason would have a
/// crash soon after pass for an end on purpose.
pub fn take_back_exit(noted: Noted) {
    {
        let mut guard = RUN.lock();
        if NOTED.compare_exchange(noted.0, 0, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        *OVER.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(record) = guard.as_mut() {
            record.change(|run| run.exit = None);
        }
    }
    crate::log::warn("app", "not exiting after all");
    exit_written();
}

/// The one way out under way: the tray's Quit, its Restart window, or an
/// update's install. Whichever claims it first (`leave`) goes, and the rest
/// do nothing meanwhile: a Restart during an install would start the very
/// exe being replaced, and an install's failure must not take back a Quit's
/// reason.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// The claim on the way out `leave` gives. Dropped without `go` (a way out
/// that failed, a panic on the way), it gives the way out back.
#[must_use]
pub struct Leaving(bool);

impl Leaving {
    /// The way out goes ahead: the claim is kept until the process ends.
    pub fn go(mut self) {
        self.0 = true;
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        if !self.0 {
            QUITTING.store(false, Ordering::SeqCst);
        }
    }
}

/// Claims the way out; None while another holds it. The guard is made only
/// for a claim that won: one made for a refused claim would give the
/// winner's claim back as it dropped.
pub fn leave() -> Option<Leaving> {
    (!QUITTING.swap(true, Ordering::SeqCst)).then(|| Leaving(false))
}

/// The reason the tray's Quit gives for the exit.
pub const QUIT_REASON: &str = "Quit from the tray menu";

/// The reason a Restart window gives for the exit.
pub const RESTART_REASON: &str = "Restart from the tray menu; the core and its sessions stay";

/// Starts the window that replaces this one (`--after`, which waits for this
/// process to be gone).
pub fn start_window_after(exe: &std::path::Path) -> Result<(), String> {
    std::process::Command::new(exe)
        .arg(AFTER_FLAG)
        .arg(std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("{} did not start: {e}", exe.display()))
}

const AFTER_FLAG: &str = "--after";

/// `luna --after <pid>`: the window a tray Restart started. It waits for the
/// one it replaces to be gone first, or the single-instance check would find
/// that one still there and hand it this launch instead. True for such a
/// launch: its claim waits out a window that outlives the wait (lib.rs `run`),
/// rather than hand itself over to one that is on its way out.
pub fn wait_for_previous() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(AFTER_FLAG) {
        return false;
    }
    if let Some(pid) = args.get(1).and_then(|a| a.parse().ok()) {
        watcher::wait_gone(pid, Duration::from_secs(30));
    }
    true
}

/// Leaves at once, for a way out that does not come from the window — the
/// PC being shut down under Luna. Does what the app's own exit would: no new
/// events, the power request let go, the run's record and the log written.
pub fn end_process() -> ! {
    crate::emit::stop();
    crate::power::clear();
    exit_written();
    crate::log::flush();
    std::process::exit(0)
}

/// `luna --watch-exit <pid> --log <path> [--core]`: runs as the watcher and
/// returns true, or false for an ordinary launch. The log is named outright:
/// the core's watcher runs from the core's copy of the exe, beside which no
/// log is kept.
pub fn watch_from_args() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(watcher::FLAG) {
        return false;
    }
    if let Some(i) = args.iter().position(|a| a == "--log") {
        if let Some(p) = args.get(i + 1) {
            crate::log::set_path(PathBuf::from(p));
        }
    }
    if args.iter().any(|a| a == "--core") {
        CORE.store(true, Ordering::Relaxed);
    }
    if let Some(pid) = args.get(1).and_then(|a| a.parse().ok()) {
        watcher::watch(pid);
    }
    true
}

/// What the watcher calls the process it watched.
#[cfg(windows)]
fn who() -> &'static str {
    if is_core() {
        "luna core"
    } else {
        "luna"
    }
}

#[cfg(windows)]
mod watcher {
    use std::os::windows::process::CommandExt;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, DETACHED_PROCESS, INFINITE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

    pub const FLAG: &str = "--watch-exit";

    /// Detached, so it has no console to lose with the sessions' ones, and out
    /// of any job Luna was started in, so closing that job does not take it.
    /// A job that forbids breaking away refuses the first try; the second
    /// still gives a watcher for every other way Luna can end. Started before
    /// any session exists, so it inherits none of their pipes.
    pub fn spawn() {
        let Ok(exe) = std::env::current_exe() else { return };
        let pid = std::process::id().to_string();
        let log = crate::log::path().to_string_lossy().into_owned();
        let start = |flags: u32| {
            std::process::Command::new(&exe)
                .args([FLAG, &pid, "--log", &log])
                .args(super::is_core().then_some("--core"))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .creation_flags(flags)
                .spawn()
        };
        if start(DETACHED_PROCESS.0 | CREATE_BREAKAWAY_FROM_JOB.0).or_else(|_| start(DETACHED_PROCESS.0)).is_err() {
            crate::log::warn("app", "could not start the exit watcher");
        }
    }

    /// Returns once `pid` has exited, or after `limit` at most.
    pub fn wait_gone(pid: u32, limit: std::time::Duration) {
        // SAFETY: a handle this function opens, waits on and closes.
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return };
            let _ = WaitForSingleObject(h, limit.as_millis() as u32);
            let _ = CloseHandle(h);
        }
    }

    pub fn watch(pid: u32) {
        // SAFETY: a handle this function opens, waits on and closes.
        let code = unsafe {
            let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return;
            };
            let waited = WaitForSingleObject(h, INFINITE);
            let mut code = 0u32;
            let got = GetExitCodeProcess(h, &mut code);
            let _ = CloseHandle(h);
            if waited != WAIT_OBJECT_0 || got.is_err() {
                return;
            }
            code
        };
        // Luna said why it left; a clean code adds nothing to that.
        let said = super::read().is_some_and(|r| r.pid == pid && r.exit.is_some());
        if said && code == 0 {
            return;
        }
        if !said {
            if let Some(mut run) = super::read().filter(|r| r.pid == pid) {
                run.ended = Some(format!("ended with exit code {code:#x}: {}", meaning(code)));
                let _ = super::save(&run);
            }
        }
        let mut line = format!("{} (pid {pid}) ended with exit code {code:#x}: {}", super::who(), meaning(code));
        // SAFETY: a plain metric query.
        if unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 {
            line.push_str("; Windows was shutting down");
        }
        let open = killers_running();
        if !open.is_empty() {
            line.push_str(&format!("; running at that moment: {}", open.join(", ")));
        }
        crate::log::warn("watch", &line);
    }

    fn meaning(code: u32) -> &'static str {
        match code {
            0 => "it exited by itself without saying why",
            1 => "terminated from outside (Task Manager's End task, taskkill /F, or another program)",
            0xFFFF_FFFF => "terminated from outside (PowerShell Stop-Process, .NET Process.Kill or similar)",
            101 => "a panic on the main thread",
            0xC000_013A => "closed as a console application (Ctrl+C or its console window closed)",
            0xC000_0005 => "crashed: access violation",
            0xC000_00FD => "crashed: stack overflow",
            0xC000_0409 => "crashed: fail-fast (an abort, an allocation failure or a stack buffer overrun)",
            0xC000_0374 => "crashed: heap corruption",
            0xC000_0017 | 0xC000_012D => "crashed: out of memory",
            0x8000_0003 => "crashed: breakpoint",
            c if c & 0xC000_0000 == 0xC000_0000 => "crashed (see the NTSTATUS code)",
            _ => "an exit code nothing in Luna uses; something else ended it",
        }
    }

    /// The usual tools for killing a process by hand. Seeing one open when
    /// Luna was terminated is a strong hint it was a person.
    fn killers_running() -> Vec<String> {
        const NAMES: [&str; 5] = ["taskmgr.exe", "procexp.exe", "procexp64.exe", "systeminformer.exe", "processhacker.exe"];
        let mut found = Vec::new();
        // SAFETY: a snapshot this function takes and closes; the entry is
        // sized as the API requires before the first call.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                if NAMES.contains(&name.to_lowercase().as_str()) && !found.contains(&name) {
                    found.push(name);
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        found
    }
}

/// Elsewhere the run record and the next start's report stand alone: a
/// non-parent cannot read another process's exit code.
#[cfg(not(windows))]
mod watcher {
    pub const FLAG: &str = "--watch-exit";
    pub fn spawn() {}
    pub fn watch(_pid: u32) {}

    /// No handle to wait on here: the process is asked after until it is gone.
    pub fn wait_gone(pid: u32, limit: std::time::Duration) {
        let deadline = std::time::Instant::now() + limit;
        while std::time::Instant::now() < deadline {
            if !crate::procs::alive(pid) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(alive: u64, answered: u64) -> Run {
        Run { pid: 7, started: 0, alive, answered, ..Run::default() }
    }

    /// A keeper of a run just begun, and its writer: `write` as slow as the
    /// test wants.
    fn keeper(write: impl Fn(&Run) -> std::io::Result<()> + Send + 'static) -> &'static Keeper {
        let keeper: &Keeper = Box::leak(Box::new(Keeper::new()));
        *keeper.lock() = Some(Record { run: Run::default(), changes: 0, written: 0, failed: None });
        std::thread::spawn(move || keeper.write_out(write));
        keeper
    }

    fn change(keeper: &Keeper, how: impl FnOnce(&mut Run)) -> Option<u64> {
        keeper.lock().as_mut().map(|record| record.change(how))
    }

    const LONG: Duration = Duration::from_secs(20);

    /// A heartbeat's write that hangs holds a way out up for as long as that
    /// one chose to wait, and once the drive answers, the way out's record is
    /// the one that stays.
    #[test]
    fn a_heartbeats_write_that_hangs_neither_holds_up_an_exit_nor_replaces_its_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run");
        let ((begun, begins), (let_go, drive)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let file = path.clone();
        let keeper = keeper(move |run| {
            begun.send(run.exit.clone()).unwrap();
            let _ = drive.recv();
            save_at(run, &file)
        });
        let beat = change(keeper, |run| run.alive = 1);
        assert!(keeper.written(beat, Duration::ZERO).is_err());
        assert_eq!(begins.recv_timeout(LONG).unwrap(), None, "the heartbeat's is being written");
        let exit = change(keeper, |run| run.exit = Some("Quit".into()));
        let began = Instant::now();
        let why = keeper.written(exit, Duration::from_millis(20)).unwrap_err();
        assert!(why.contains("did not answer") && began.elapsed() < Duration::from_secs(5), "{why}: {:?}", began.elapsed());
        drop(let_go);
        assert_eq!(keeper.written(exit, LONG), Ok(()));
        let on_disk: Run = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((on_disk.exit.as_deref(), on_disk.alive), (Some("Quit"), 1));
    }

    /// A record that cannot be written says why, and is no success until a
    /// later one is written.
    #[test]
    fn a_record_that_cannot_be_written_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("gone");
        let path = folder.join("run");
        let keeper = keeper(move |run| save_at(run, &path));
        let failed = change(keeper, |run| run.exit = Some("Quit".into()));
        assert!(keeper.written(failed, LONG).is_err());
        std::fs::create_dir(&folder).unwrap();
        let again = change(keeper, |_| {});
        assert_eq!(keeper.written(again, LONG), Ok(()));
    }

    /// The waits of a way out share one limit, whatever is done between them,
    /// and each gets a moment once it is over.
    #[test]
    fn the_waits_of_a_way_out_share_one_limit() {
        let began = Instant::now();
        let left = |ms| left_at(began + WAY_OUT, began + Duration::from_millis(ms)).as_millis();
        assert_eq!([0, 700, 1980, 60_000].map(left), [2000, 1300, 50, 50]);
    }

    /// Only a way out that is noted has one limit for all its waits, counted
    /// from where it began. Without one, a panic that was caught takes nothing
    /// from the next or from a way out, and one taken back leaves nothing of
    /// its limit.
    #[test]
    fn only_a_way_out_that_is_noted_shares_its_time() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let later = || {
            std::thread::sleep(Duration::from_millis(20));
            deadline()
        };
        let panicked = deadline();
        assert!(later() > panicked, "a caught panic's limit is its own");
        let began = Instant::now() - Duration::from_millis(1500);
        let install = exiting_since("installing the update", began).expect("nothing was noted");
        assert_eq!((deadline(), later()), (began + WAY_OUT, began + WAY_OUT));
        assert!(exiting("Quit from the tray menu").is_none());
        assert_eq!(deadline(), began + WAY_OUT, "one refused moves nothing");
        take_back_exit(install);
        assert!(deadline() > began + WAY_OUT + Duration::from_secs(1), "the limit of one taken back is gone");
    }

    /// A loop the test runs by hand: the pings it was sent and has not run.
    type Pings = std::sync::Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>;

    fn a_loop() -> (Pings, Ping) {
        let pings = Pings::default();
        let theirs = pings.clone();
        (
            pings,
            Box::new(move |f| {
                theirs.lock().unwrap().push(f);
                true
            }),
        )
    }

    /// A heart beaten at the times the test gives, in seconds: awake, slept.
    struct Beats {
        heart: Heart,
        said: Vec<String>,
    }

    impl Beats {
        fn new() -> Beats {
            Beats { heart: Heart::new(Self::at(0, 0)), said: Vec::new() }
        }
        fn at(awake: u64, slept: u64) -> Now {
            Now { awake: awake * 1000, slept: slept * 1000, wall: 1_000_000_000 + (awake + slept) * 1000 }
        }
        fn beat(&mut self, now: Now, ping: Option<&Ping>) -> u64 {
            let said = &mut self.said;
            self.heart.beat(now, ping, &mut |level, line| said.push(format!("{level} {line}"))) / 1000
        }
    }

    /// The warning's age is the unanswered ping's, said once, and only one
    /// ping waits in a stuck loop.
    #[test]
    fn a_loop_that_does_not_answer_is_said_by_the_age_of_its_ping() {
        let (pings, ping) = a_loop();
        let mut beats = Beats::new();
        let quiet: Vec<u64> = (1..=6).map(|n| beats.beat(Beats::at(n * 10, 0), Some(&ping))).collect();
        assert_eq!(quiet, [0, 10, 20, 30, 40, 50], "sent at 10");
        assert_eq!(beats.said, ["WARN the event loop has not answered for 30s"]);
        assert_eq!(pings.lock().unwrap().len(), 1);
        for f in std::mem::take(&mut *pings.lock().unwrap()) {
            f();
        }
        assert_eq!(beats.beat(Beats::at(70, 0), Some(&ping)), 0);
        assert!(beats.said[1].starts_with("INFO the event loop answers again"), "{:?}", beats.said);
        assert_eq!((beats.said.len(), pings.lock().unwrap().len()), (2, 1), "asked again");
    }

    /// The heartbeat's own thread held up is its own line: it is no word on
    /// the loop, which may have been held with it and answers at its next
    /// turn. One that then still does not is said by its true age.
    #[test]
    fn a_heartbeat_held_up_is_not_taken_for_a_quiet_loop() {
        let (pings, ping) = a_loop();
        let mut beats = Beats::new();
        beats.beat(Beats::at(10, 0), Some(&ping));
        let held = beats.beat(Beats::at(63, 0), Some(&ping));
        assert_eq!(beats.said, ["WARN the heartbeat itself was held up for 43s"]);
        // Ended here, the next start has no word on the loop either.
        let told = describe_unannounced(&run(100_000, 100_000 - held * 1000), None);
        assert!(!told.contains("frozen"), "{told}");
        assert_eq!(beats.beat(Beats::at(73, 0), Some(&ping)), 63, "the record has its true age");
        assert_eq!(beats.said[1..], ["WARN the event loop has not answered for 63s"]);
        assert_eq!(pings.lock().unwrap().len(), 1);

        // Its ping answered by the next beat: nothing to say of the loop.
        let (pings, ping) = a_loop();
        let mut beats = Beats::new();
        beats.beat(Beats::at(10, 0), Some(&ping));
        beats.beat(Beats::at(63, 0), Some(&ping));
        for f in std::mem::take(&mut *pings.lock().unwrap()) {
            f();
        }
        beats.beat(Beats::at(73, 0), Some(&ping));
        assert_eq!(beats.said.len(), 1, "{:?}", beats.said);
    }

    /// The core has no loop: nothing is ever said of one, a held heartbeat is.
    #[test]
    fn without_a_loop_nothing_is_said_of_one() {
        let mut beats = Beats::new();
        for n in 1..=10 {
            assert_eq!(beats.beat(Beats::at(n * 10, 0), None), 0);
        }
        assert!(beats.said.is_empty(), "{:?}", beats.said);
        beats.beat(Beats::at(153, 0), None);
        assert_eq!(beats.said, ["WARN the heartbeat itself was held up for 43s"]);
    }

    /// A night asleep is no time the loop owed an answer in, nor any the
    /// heartbeat was late by, and neither is the wall clock being set.
    #[test]
    fn a_sleep_and_a_set_clock_count_for_nothing() {
        let (_pings, ping) = a_loop();
        let mut beats = Beats::new();
        beats.beat(Beats::at(10, 0), Some(&ping));
        assert_eq!(beats.beat(Beats::at(20, 30_000), Some(&ping)), 10);
        assert!(beats.said.len() == 1 && beats.said[0].starts_with("WARN woke after 30000s asleep"), "{:?}", beats.said);
        let ahead = Now { wall: 9_000_000_000, ..Beats::at(30, 30_000) };
        assert_eq!(beats.beat(ahead, Some(&ping)), 20);
        assert_eq!(beats.said.len(), 1, "{:?}", beats.said);
    }

    /// A loop that has ended drops its ping: it is not said to be quiet
    /// through a quit that takes minutes, nor asked again.
    #[test]
    fn a_loop_that_is_gone_is_not_a_quiet_one() {
        let (pings, ping) = a_loop();
        let mut beats = Beats::new();
        beats.beat(Beats::at(10, 0), Some(&ping));
        pings.lock().unwrap().clear();
        for n in 2..=20 {
            assert_eq!(beats.beat(Beats::at(n * 10, 0), Some(&ping)), 0);
        }
        assert!(beats.said.is_empty(), "{:?}", beats.said);
        assert!(pings.lock().unwrap().is_empty(), "asked again");
    }

    #[test]
    fn a_freeze_before_the_end_is_named() {
        let s = describe_unannounced(&run(100_000, 10_000), Some(0));
        assert!(s.contains("frozen"), "{s}");
        let s = describe_unannounced(&run(100_000, 95_000), Some(0));
        assert!(!s.contains("frozen"), "{s}");
    }

    #[test]
    fn the_crash_screen_says_what_the_hook_and_the_watcher_saw() {
        let said = || describe_unannounced(&run(100_000, 100_000), None);
        assert_eq!(crash_reason(&run(1, 1), "nothing saw".into()), "nothing saw");
        let panicked = Run { panic: Some("index out of bounds at src/board.rs:9".into()), ..run(1, 1) };
        assert_eq!(crash_reason(&panicked, said()), "a panic: index out of bounds at src/board.rs:9");
        let both = Run { ended: Some("ended with exit code 0x65: a panic on the main thread".into()), ..panicked };
        assert_eq!(
            crash_reason(&both, said()),
            "a panic: index out of bounds at src/board.rs:9; ended with exit code 0x65: a panic on the main thread"
        );
    }

    /// One way out at a time: a second claim is refused while the first
    /// holds; one that failed (dropped) frees it, one that went keeps it.
    /// A refused claim gives nothing back: a third is refused as well.
    #[test]
    fn one_way_out_holds_the_claim_until_it_goes_or_fails() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let first = leave().expect("nothing holds it");
        assert!(leave().is_none(), "a Restart during an install");
        assert!(leave().is_none(), "a Quit after the refused Restart");
        drop(first);
        let again = leave().expect("freed by the failure");
        again.go();
        assert!(leave().is_none(), "kept by the way out that went");
        QUITTING.store(false, Ordering::SeqCst);
    }

    /// Only the way out whose reason was noted takes it back, by its own
    /// token: not one refused because another's came first, not a token
    /// already used.
    #[test]
    fn only_the_way_out_that_noted_the_reason_takes_it_back() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let quit = exiting("Quit from the tray menu").expect("nothing was noted");
        assert!(exiting("installing the update").is_none(), "the Quit's reason stands");
        take_back_exit(quit);
        assert_eq!(NOTED.load(Ordering::SeqCst), 0);
        let install = exiting("installing the update").expect("taken back, so free");
        take_back_exit(quit);
        assert_eq!(NOTED.load(Ordering::SeqCst), install.0, "an old token takes back nothing");
        take_back_exit(install);
        assert_eq!(NOTED.load(Ordering::SeqCst), 0);
    }

    /// The claim and the reason are the process's: their tests take turns.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn a_boot_after_the_last_sign_of_life_is_reported() {
        assert!(describe_unannounced(&run(100_000, 100_000), Some(200_000)).contains("the system booted again"));
        assert!(!describe_unannounced(&run(100_000, 100_000), Some(50_000)).contains("the system booted again"));
        assert!(!describe_unannounced(&run(100_000, 100_000), None).contains("the system booted again"));
    }
}
