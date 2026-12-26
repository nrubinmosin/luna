//! The core: this same exe started as `--core`, where the sessions live
//! independently of the visible window. The Windows core has a hidden
//! message window for session-end notifications.
//!
//! The window starts it (corelink.rs) and stays connected; the core outlives
//! a window that crashes, hangs or is killed, and a window started after
//! finds it again through `<data>/core/core.json`, which names its endpoint
//! (endpoint/). Who may connect is the OS's to say (peer.rs): there is no
//! token. One core per data dir — a lock file held for the core's life sees
//! to that, and the OS lets go of it however the core ends. With no connected
//! window and no session for a while, the core leaves by itself.
//!
//! Everything that runs the sessions runs here: the ptys (pty/), the hooks'
//! listener and the agents' MCP server (hub.rs, agents/), the sessions'
//! records and power (activity/, power/). What they send the page goes to
//! every connected window; what the page asks of them comes in by name
//! (corecmd.rs).

use crate::admit::{Deadline, Slot, Slots};
use crate::corecmd::Lane;
use crate::endpoint::{Listener, Stream};
use crate::environments::coordinator;
use crate::ipc::{self, Discovery, Event, Hello, Req, Res, Welcome};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const FLAG: &str = "--core";
/// How long the core waits with no window and no session before it goes.
const IDLE_EXIT: Duration = Duration::from_secs(10 * 60);
/// Frames queued for one window before it counts as gone: a page that stopped
/// reading must not make a session's output wait. It reconnects and each of
/// its terminals reattaches from the scrollback.
const QUEUE: usize = 8192;
/// The same in bytes: a frame of a session's output, or a reattach's
/// scrollback, can run to megabytes, and `QUEUE` of them is more than a
/// window that stopped reading should have the core hold.
const QUEUE_BYTES: u64 = 64 * 1024 * 1024;
/// Connections let in at once before their hello: only this user's own
/// processes get this far (peer.rs), but one of them stuck, or many at once,
/// gets no more than this. Windows and one-off commands each say hello at
/// once, so this is never full in use.
const STRANGERS: usize = 32;
/// For the whole hello, from the connection on: a window sends it at once,
/// and gives up on a core that has not answered within as long (corelink.rs).
const HELLO_DEADLINE: Duration = Duration::from_secs(5);
/// A hello's frame: a role and a number, far smaller than this.
const HELLO_MAX: usize = 4096;

/// A connected window's outgoing queue, and its end of the connection to
/// close if it falls behind.
struct Window {
    id: u64,
    native: bool,
    tx: Outbox,
    stream: Stream,
}

/// A connection's outgoing queue, bounded both in frames (`QUEUE`) and in
/// the bytes not written yet (`QUEUE_BYTES`); past either it is full, as a
/// window that stopped reading. One frame alone may be larger than the bound.
#[derive(Clone)]
struct Outbox {
    tx: SyncSender<(Instant, Vec<u8>)>,
    /// Bytes queued and not written; the connection's writer gives back
    /// what it has written.
    waiting: Arc<crate::backlog::Backlog>,
}

impl Outbox {
    /// A queue of `frames` and the end its writer reads.
    fn new(frames: usize) -> (Outbox, std::sync::mpsc::Receiver<(Instant, Vec<u8>)>) {
        let (tx, rx) = sync_channel(frames);
        (Outbox { tx, waiting: Arc::default() }, rx)
    }

    fn try_send(&self, frame: Vec<u8>) -> Result<(), TrySendError<Vec<u8>>> {
        let len = frame.len() as u64;
        if self.waiting.reserve(len, QUEUE_BYTES).is_err() {
            return Err(TrySendError::Full(frame));
        }
        self.tx.try_send((Instant::now(), frame)).map_err(|error| {
            self.waiting.release(len);
            match error {
                TrySendError::Full((_, frame)) => TrySendError::Full(frame),
                TrySendError::Disconnected((_, frame)) => TrySendError::Disconnected(frame),
            }
        })
    }
}

static WINDOWS: Mutex<Vec<Window>> = Mutex::new(Vec::new());
/// Since when nothing has kept the core: no window, no session. Epoch ms.
static ALONE_SINCE: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `luna --core --data-dir <dir> --log <path> --window-exe <path>`: runs as the
/// core and returns true, or false for an ordinary launch.
pub fn from_args() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some(FLAG) {
        return false;
    }
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let (Some(data), Some(log)) = (value("--data-dir"), value("--log")) else {
        return true;
    };
    crate::log::set_path(log);
    crate::log::set_role("core");
    crate::diagnostics::start(false);
    if let Err(why) = crate::core_volume::init(&data) {
        crate::log::error("core", &why);
        eprintln!("luna: {why}");
        return true;
    }
    crate::paths::set_data_dir(data);
    if let Some(exe) = value("--window-exe") {
        crate::power::set_window_exe(exe);
    }
    crate::log::install_panic_hook();
    if let Err(why) = crate::environments::check_core_setup() {
        crate::log::error("core", why);
        return true;
    }
    let probe = args.iter().any(|arg| arg == "--environment-probe") && crate::core_volume::root().is_some();
    run(probe);
    true
}

/// `luna --core-fingerprint <file>`: writes this build's core fingerprint to
/// the file and returns true; an exe built for the windows subsystem has no
/// console to print to. The release publishes the fingerprint with the update,
/// so a window can tell an update that leaves the core as it is, and reads it
/// from the file build.rs leaves beside the exe; on Windows,
/// scripts/release-bundle.ps1 asks the exe too and stops if the two differ.
pub fn fingerprint_from_args() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--core-fingerprint") {
        return false;
    }
    if let Some(file) = args.get(1) {
        let _ = write_fingerprint(Path::new(file));
    }
    true
}

fn write_fingerprint(file: &Path) -> io::Result<()> {
    std::fs::write(file, env!("LUNA_CORE_FP"))
}

/// `luna --stop-core`: has the running core stop — its sessions quit first —
/// and returns true once it is gone. For the uninstaller, which cannot remove
/// the copy of the exe a running core holds. A core still running after it
/// (one held for an update refuses, `requests`) ends the process with
/// `STILL_RUNNING`: the uninstaller then leaves the core's folder, whose
/// `core.json` is how a window finds that core.
pub fn stop_from_args() -> bool {
    if std::env::args().nth(1).as_deref() != Some("--stop-core") {
        return false;
    }
    if crate::corelink::shut_down().is_err() {
        std::process::exit(STILL_RUNNING);
    }
    true
}

/// `--stop-core`'s exit code where a core still runs (windows/hooks.nsh).
const STILL_RUNNING: i32 = 3;

/// Why `hold_data_dir` left the data folder alone.
#[derive(Debug)]
enum Unheld {
    /// `core/` or the lock file in it is not to be had.
    Folder(io::Error),
    /// Another core has the lock.
    Taken(std::fs::TryLockError),
}

/// The core's folder, as `prepare` makes it, and `core.lock` in it, held for
/// as long as the file is open: a second core started meanwhile finds it taken
/// and leaves the first one be. The pass over the data folder (`protect`) is
/// the holder's alone, as it keeps each folder it is in from being renamed,
/// which the holder does to put a CLI's new version in place (cli.rs).
/// Only where `core/` or the lock file is not to be had does it come before
/// the lock: one that belongs to another user is refused until the pass has
/// taken it over, and nobody could have started a core on it.
fn hold_data_dir(prepare: impl Fn() -> io::Result<PathBuf>, protect: impl Fn()) -> Result<(PathBuf, std::fs::File), Unheld> {
    // Owner-only: off Windows the core's socket is in it, and the folder's
    // mode is what keeps other users from reaching it.
    let open = || {
        let dir = prepare()?;
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("core.lock"))?;
        Ok((dir, lock))
    };
    let (_, lock) = open()
        .or_else(|_: io::Error| {
            protect();
            open()
        })
        .map_err(Unheld::Folder)?;
    lock.try_lock().map_err(Unheld::Taken)?;
    protect();
    // The pass leaves it the data folder's access, which may be others' too
    // where the pass failed.
    let dir = prepare().map_err(Unheld::Folder)?;
    Ok((dir, lock))
}

fn run(probe: bool) {
    // Before the first line this process logs.
    crate::log::start_queue();
    // A failed pass over the data folder is logged and shown in Settings'
    // checks; the token folders are made private regardless.
    let (dir, _lock) = match hold_data_dir(ipc::make_core_dir, || drop(crate::paths::protect_data_dir())) {
        Ok(held) => held,
        Err(Unheld::Folder(e)) => {
            crate::log::error("core", &format!("cannot prepare {}: {e}", ipc::core_dir().display()));
            return;
        }
        Err(Unheld::Taken(_error)) => {
            #[cfg(target_os = "linux")]
            if !probe && crate::core_volume::root().is_some() && matches!(_error, std::fs::TryLockError::WouldBlock) {
                // Let this relay wait for the winner's discovery. Only the
                // singleton owner applies a seed or starts services.
                let _ = crate::environments::seed::before_restore(false, &mut None);
            }
            crate::log::info("core", "another core already runs for this data dir");
            return;
        }
    };

    #[cfg(target_os = "linux")]
    let mut retired = None;
    #[cfg(target_os = "linux")]
    if !probe && crate::core_volume::root().is_some() {
        if let Err(why) = crate::environments::seed::before_restore(true, &mut retired) {
            crate::log::error("core", &format!("guest start refused: {why}"));
            return;
        }
        #[cfg(luna_test)]
        crate::log::info("core", &format!("verified guest settings before restore, max helpers {}", crate::settings::get().max_helpers));
    }
    let started = now_ms();
    crate::log::start(&format!(
        "starting luna core {} build {} core {}",
        env!("CARGO_PKG_VERSION"),
        env!("LUNA_BUILD"),
        env!("LUNA_CORE_FP")
    ));
    // Run as administrator, the core still answers, so that a window hears
    // why, but starts nothing: every request but `info` and `shutdown` is
    // refused (`requests`), and nothing below that would start a session or
    // helper of its own accord runs.
    let refused = crate::elevation::refusal();
    if let Some(why) = refused {
        crate::log::error("core", &format!("{why} The core starts no session or helper."));
    }
    crate::lifecycle::start_core();
    #[cfg(windows)]
    if !probe {
        crate::sysmenu::watch_core_session_end();
    }
    crate::checkout::sweep_ignore_repos(&dir);
    sweep_old_copies();
    keep_full_speed();
    crate::peer::note_launch();

    // Sockets a core before this one left behind, gone with it.
    #[cfg(unix)]
    crate::endpoint::sweep_stale();
    let endpoint = crate::endpoint::fresh_name();
    let listener = match Listener::bind(&endpoint) {
        Ok(l) => l,
        Err(e) => {
            crate::log::error("core", &format!("cannot listen: {e}"));
            return;
        }
    };

    // What the sessions send the page goes to every window there is.
    crate::emit::install(broadcast);
    if refused.is_none() && !probe {
        // A CLI rollback the last core went away in the middle of, finished
        // before any session starts on the version it was rolling back from.
        crate::cli::finish_rollbacks();
        // The helpers the last core left and what it kept of the chats, before a
        // window or an MCP call can ask after them.
        // An update's stop the last core of this build left standing, first:
        // nothing it restores may start while it stands.
        crate::agents::restore_update_stop();
        // Before anything goes by them, a thread of its own included: with none
        // read, nothing starts (`crate::starts`) until they are, and a look
        // before this one would take a file being replaced for a first run.
        let settings_read = crate::settings::first_read();
        // Here and not in the window: session_meta, which turns a Claude
        // transcript's tokens into a share of the window, runs in this process.
        crate::claude::context::refresh_soon();
        #[cfg(target_os = "linux")]
        crate::library::exchange::watch();
        crate::agents::restore_chats();
        #[cfg(target_os = "linux")]
        crate::guest_attachment::start();
        crate::background::restore(
            #[cfg(target_os = "linux")]
            retired,
        );
        crate::agents::take_up_spawns();
        crate::library::note_retired_system();
        crate::library::merge_old_notes_now();
        // The hook listener before any session can be spawned with hooks
        // pointing at it; the records' reads feed power/ from then on.
        crate::hub::start();
        crate::agents::init();
        crate::agents::register_dev_caller();
        if !settings_read {
            crate::background::hold_resumes();
        }
        crate::activity::start();
        crate::pty::prune_session_files_periodically();
        crate::media::prune_periodically();
        crate::log::info("core", "starting CLI refresh and account settings sync services");
        crate::cli::refresh_periodically();
        if settings_read {
            go_on();
        } else {
            crate::settings::watch(settings_read_late);
        }
        if crate::core_volume::root().is_none() {
            coordinator::watch();
        }
    }

    let found = Discovery {
        incarnation: Some(ipc::incarnation()),
        pid: std::process::id(),
        created_ms: crate::procs::created_ms(std::process::id()).unwrap_or(0),
        #[cfg(target_os = "linux")]
        start_ticks: crate::procs::started_of(std::process::id()),
        #[cfg(target_os = "linux")]
        boot_id: crate::keeper::kernel_boot_id(),
        proto: ipc::PROTO,
        endpoint: endpoint.clone(),
    };
    if let Err(e) = write_discovery(&found) {
        crate::log::error("core", &format!("cannot write core.json: {e}"));
        return;
    }
    #[cfg(unix)]
    let _ = ENDPOINT.set(crate::endpoint::socket_path(&endpoint));

    ALONE_SINCE.store(started, Ordering::SeqCst);
    if !probe {
        std::thread::spawn(leave_when_alone);
    }
    let strangers = Slots::new(STRANGERS);
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(e) => {
                // Not a client's doing: the OS refused the next instance. Said
                // once a second at most, and tried again.
                crate::log::warn("core", &format!("cannot accept on the endpoint: {e}"));
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        // Past the cap the connection is closed at once, with nothing said.
        let Some(slot) = strangers.take() else { continue };
        std::thread::spawn(move || {
            if let Err(e) = serve_mode(stream, slot, started, probe) {
                crate::log::info("core", &format!("connection ended: {e}"));
            }
        });
    }
}

/// What a core does by itself that goes by the settings, once in its life: as
/// it starts, or when they read at last (`settings_read_late`). Reattaching or
/// restarting a window does not start another pass.
fn go_on() {
    crate::background::resume_stopped();
    crate::account_settings::sync_on_start();
}

/// `go_on` of a core that started without its settings, with what else that
/// start left.
fn settings_read_late() {
    crate::library::merge_old_notes_now();
    go_on();
    // On the watch's thread, with no lock held: no need of `starts::reopened`.
    if crate::starts::open_to_all() {
        crate::background::resume_waiting();
    }
}

/// The socket file to take along on the way out, off Windows, where a pipe
/// goes with its process.
#[cfg(unix)]
static ENDPOINT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Through a temporary file, so a window never reads half of it. Private to
/// this user like everything in the core folder, though it holds nothing that
/// lets anyone in.
fn write_discovery(d: &Discovery) -> io::Result<()> {
    crate::secret::write_private(&ipc::discovery_file(), &serde_json::to_vec(d)?)
}

/// Leaves, taking `core.json` along so no window tries the dead endpoint.
/// Every session is stopped first (`wind_down`: Claude Code by a signal, its
/// worktree kept), so each leaves its transcript whole, and a worktree
/// Claude Code is removing is let finish; a background helper's turn has no
/// quit to be asked and is stopped, its process tree with it, so nothing runs
/// on unowned.
#[cfg(not(test))]
pub(crate) fn leave(reason: &str) -> ! {
    leave_telling(reason, &|_| {})
}

/// `leave`, telling `tell` how many worktree removals it waits for before it
/// does (`see_removals_out`): the window that asked it to stop waits as long.
#[cfg(not(test))]
fn leave_telling(reason: &str, tell: &dyn Fn(usize)) -> ! {
    // Its record is waited for at the end (`end_process`).
    crate::lifecycle::mark_exit(reason, Instant::now());
    let _ = std::fs::remove_file(ipc::discovery_file());
    #[cfg(unix)]
    if let Some(socket) = ENDPOINT.get() {
        let _ = std::fs::remove_file(socket);
    }
    std::thread::scope(|s| {
        // Model lookups now borrow their account on the core. Give the CLI
        // its cleanup grace before ending the process, alongside PTY shutdown.
        s.spawn(crate::claude::models::wait_for_asks);
        s.spawn(coordinator::retire_sidecars);
        wind_down(crate::agents::Stop::Leaving);
        see_removals_out(tell);
    });
    crate::lifecycle::end_process()
}

/// Waits, up to `pty::REMOVAL_WAIT`, for every worktree Claude Code is
/// removing, and for every session taken out of the map and still being
/// asked to quit, a delete's CLI among them, which may begin one
/// (`PtyManager::removals_pending`): a chat deleted just before, a person's
/// `/exit`. A removal past its own `REMOVAL_WAIT` is still among them, and
/// waited for again here, as long. The core holds each session's terminal, and its end
/// would close them mid-removal (Claude Code takes that as SIGHUP and stops
/// waiting for it), leaving the tree half deleted. A chat's job is not tied
/// to the core (procs/), so untying it would save nothing. `tell` hears how
/// many first, for the window that asked the core to stop, which then waits
/// as long (corelink.rs `stop_as`). A PC going down does not come here: the
/// OS gives it no ten minutes.
#[cfg(not(test))]
fn see_removals_out(tell: &dyn Fn(usize)) {
    let pm = crate::pty::manager();
    let pending = pm.removals_pending();
    if pending == 0 {
        return;
    }
    tell(pending);
    crate::log::info("core", &format!("waiting up to {:?} for {pending} worktree removal(s) before leaving", crate::pty::REMOVAL_WAIT));
    let left = pm.wait_for_removals(crate::pty::REMOVAL_WAIT);
    if left > 0 {
        crate::log::warn("core", &format!("leaving with {left} worktree removal(s) still running"));
    }
}

/// In a test, the core's leaving would end the test run: it panics instead,
/// which the request tests catch (`asked`).
#[cfg(test)]
pub(crate) fn leave(reason: &str) -> ! {
    panic!("{LEFT}: {reason}")
}

#[cfg(test)]
fn leave_telling(reason: &str, _tell: &dyn Fn(usize)) -> ! {
    leave(reason)
}

#[cfg(test)]
const LEFT: &str = "the core left";

static WIND_DOWN: Mutex<bool> = Mutex::new(false);

/// Stops every session so that the next core takes them up where they stood: what
/// a core leaving does, and a shutdown or restart of the PC. The chats' ties stay
/// frozen until `why` is called off (`agents::thaw_chats`), or the process ends.
/// Returns how many chats were closed. A worktree Claude Code is removing is
/// let finish (pty `see_removal_out`); a core leaving waits for it after this
/// (`see_removals_out`).
pub fn wind_down(why: crate::agents::Stop) -> usize {
    let mut leaving = WIND_DOWN.lock().unwrap_or_else(|err| err.into_inner());
    if *leaving {
        return 0;
    }
    *leaving = why == crate::agents::Stop::Leaving;
    crate::background::stop_all(why);
    crate::agents::freeze_chats(why);
    crate::pty::manager().shut_down_all(crate::pty::GRACE)
}

pub fn reopen_helpers_after_power() {
    let leaving = WIND_DOWN.lock().unwrap_or_else(|err| err.into_inner());
    if !*leaving {
        crate::background::reopen();
    }
}

fn leave_when_alone() {
    loop {
        std::thread::sleep(Duration::from_secs(30));
        let local_work = || {
            !WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
                || crate::pty::manager().live_count() > 0
                || crate::pty::manager().removals_pending() > 0
                || crate::background::running() > 0
        };
        if local_work() || coordinator::busy() {
            ALONE_SINCE.store(now_ms(), Ordering::SeqCst);
            continue;
        }
        if now_ms().saturating_sub(ALONE_SINCE.load(Ordering::SeqCst)) >= IDLE_EXIT.as_millis() as u64 {
            if let (Ok(_work), Ok(_leaving)) = (coordinator::seal(false), crate::agents::admit_shutdown(None, false)) {
                // Guest confirmation can take several seconds. A new
                // window or a launch during that wait cancels idle exit.
                if !local_work() {
                    leave("no window and no session for ten minutes");
                }
                ALONE_SINCE.store(now_ms(), Ordering::SeqCst);
            }
        }
    }
}

/// The copies of the exe older builds of the core ran from (corelink.rs).
/// One still running cannot be deleted, and stays until a later sweep.
fn sweep_old_copies() {
    let Ok(entries) = std::fs::read_dir(ipc::core_dir()) else { return };
    let mine = ipc::copy_key();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let is_copy = name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit());
        if is_copy && name != mine && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Windows puts a process with no window of its own on efficiency mode when
/// it decides to — slower timers, lower clocks — and the sessions' output
/// would crawl with it. Opted out for the core's life.
#[cfg(windows)]
fn keep_full_speed() {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: the current process's pseudo-handle and a struct of the size
    // passed.
    let set = unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const std::ffi::c_void,
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    };
    if let Err(e) = set {
        crate::log::warn("core", &format!("could not opt out of efficiency mode: {e}"));
    }
}

#[cfg(not(windows))]
fn keep_full_speed() {}

/// Whether a window is linked to this core, hidden or not.
pub(crate) fn has_window() -> bool {
    !WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// A held request belongs to exactly one same-build native UI pipe.
pub(crate) fn approval_window() -> Option<u64> {
    WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|w| w.native).map(|w| w.id)
}

pub(crate) fn held_request(id: u64, payload: serde_json::Value) -> bool {
    let Ok(frame) = ipc::encode(ipc::EVENT, &Event { event: "docker-proxy://held".into(), payload }) else { return false };
    let mut windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(i) = windows.iter().position(|w| w.native && w.id == id) else { return false };
    if windows[i].tx.try_send(frame).is_ok() {
        return true;
    }
    // Losing a cancellation would strand the dialog. Invalidate this
    // attachment just as broadcast does for a stalled reader.
    windows.remove(i).stream.shutdown();
    false
}

/// The core's `emit::to_ui`: the event goes into every window's queue. A
/// window whose queue is full has stopped reading; it is let go rather than
/// waited for.
fn broadcast(event: &str, payload: serde_json::Value) {
    let Ok(frame) = ipc::encode(ipc::EVENT, &Event { event: event.to_string(), payload }) else { return };
    let mut windows = {
        let _time = crate::diagnostics::time("lock-wait", "broadcast-windows");
        WINDOWS.lock().unwrap_or_else(|e| e.into_inner())
    };
    windows.retain(|w| match w.tx.try_send(frame.clone()) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            crate::log::warn("core", "a window fell behind on the sessions' output; letting it go");
            w.stream.shutdown();
            false
        }
        Err(TrySendError::Disconnected(_)) => false,
    });
}

/// The first frame of a connection, which must be a hello: read within
/// `within` and `HELLO_MAX` bytes, the stranger's slot held until then.
fn first_frame(stream: &Stream, _slot: Slot, within: Duration) -> io::Result<(u8, Vec<u8>)> {
    let frame = ipc::read_frame_within(&mut Deadline::new(stream, within), HELLO_MAX)?;
    stream.set_read_timeout(None)?;
    Ok(frame)
}

#[cfg(test)]
fn hello(stream: &Stream, slot: Slot, within: Duration) -> io::Result<(u64, Hello)> {
    parse_hello(first_frame(stream, slot, within)?)
}

fn parse_hello((kind, payload): (u8, Vec<u8>)) -> io::Result<(u64, Hello)> {
    let first: Option<Req> = (kind == ipc::REQ).then(|| serde_json::from_slice(&payload).ok()).flatten();
    first
        .filter(|r| r.cmd == "hello")
        .and_then(|r| Some((r.id, serde_json::from_value::<Hello>(r.args).ok()?)))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no valid hello"))
}

/// One connection: who opened it, the hello, then requests until the other
/// end goes.
fn serve_mode(mut stream: Stream, slot: Slot, started: u64, probe: bool) -> io::Result<()> {
    // Who opened the endpoint decides, before anything is read: this user's
    // own processes, unconfined, at the core's integrity (peer.rs, threat
    // model F3). Fail closed, and say nothing back. A core run as
    // administrator, which does no work, lets an ordinary window in below its
    // integrity to stop it and nothing else (`stop_only`): that window has
    // no other way to.
    let (stop_only, peer) = match crate::peer::admission(&stream, crate::elevation::refusal().is_some()) {
        Ok(admitted) => (admitted.stop_only, admitted.pid),
        Err(why) => {
            crate::log::warn("core", &format!("refused a connection to the core: {why}"));
            stream.shutdown();
            return Ok(());
        }
    };
    let frame = first_frame(&stream, slot, HELLO_DEADLINE)?;
    if frame.0 == crate::environments::control::OPEN {
        #[cfg(target_os = "linux")]
        if !probe && !stop_only && peer != 0 && crate::elevation::refusal().is_none() {
            return crate::environments::control::serve(&stream, &frame.1);
        }
        return Ok(());
    }
    let (first_id, hello) = parse_hello(frame)?;
    if matches!(hello.role.as_str(), "guest-control" | "environment-maintenance") {
        return Ok(());
    }
    if hello.proto != ipc::PROTO {
        let err = format!("protocol {} spoken here, {} asked for", ipc::PROTO, hello.proto);
        ipc::send(&mut stream, ipc::RES, &Res { id: first_id, ok: None, err: Some(err) })?;
        return Ok(());
    }
    if probe {
        if hello.role == "environment-probe" {
            let welcome = serde_json::to_value(Welcome::of_this_process(started))?;
            ipc::send(&mut stream, ipc::RES, &Res { id: first_id, ok: Some(welcome), err: None })?;
        }
        return Ok(());
    }
    // The caller, by its process: an update's stop stands against a
    // `shutdown` from any but the window that asked for it (`requests`).
    let caller = (peer != 0).then(|| crate::agents::Window::of(peer));
    // The window: what it says of its build may call off an update's stop
    // that no install followed (agents `window_came`), and its asking for
    // that stop is noted (`requests`).
    let welcome = Welcome::of_this_process(started);
    let guest_ui = hello.role == "guest-ui"
        && !stop_only
        && hello.guest.as_ref().is_some_and(|id| id.accepts(&welcome))
        && hello.version.as_deref() == Some(welcome.version.as_str())
        && hello.fingerprint.as_deref() == Some(welcome.fingerprint.as_str());
    // A one-shot Quit never registers as a window.
    let is_window = subscribes(&hello.role, guest_ui);
    let window = caller.filter(|_| is_window && !stop_only);
    if let Some(window) = window {
        crate::agents::window_came(window, hello.fingerprint.as_deref());
    }
    let welcome = serde_json::to_value(welcome).ok();
    ipc::send(&mut stream, ipc::RES, &Res { id: first_id, ok: welcome, err: None })?;
    if hello.role == "guest-ui" && !guest_ui {
        return Ok(());
    }

    // Everything this connection is sent from here on goes through its queue
    // and one writer thread, so answers and events never interleave mid-frame.
    let (tx, rx) = Outbox::new(QUEUE);
    let mut out = stream.try_clone()?;
    let waiting = Arc::clone(&tx.waiting);
    std::thread::spawn(move || {
        for (queued, frame) in rx {
            let waited = queued.elapsed();
            if waited >= crate::diagnostics::SLOW {
                crate::diagnostics::record("broadcast-queue-wait", "window-connection", waited.as_millis() as u64);
            }
            let _time = crate::diagnostics::time("broadcast-write", "window-connection");
            if out.write_all(&frame).and_then(|()| out.flush()).is_err() {
                break;
            }
            waiting.release(frame.len() as u64);
        }
        out.shutdown();
    });

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let coordinator = coordinator::Connection::admitted(&hello, window.is_some()).map(|c| c.on_window(id));
    // One let in only to stop the core hears none of its events either.
    if is_window && !stop_only {
        let mut windows = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        windows.push(Window { id, native: coordinator.is_some(), tx: tx.clone(), stream: stream.try_clone()? });
        drop(windows);
        crate::agents::operator::show_open();
    }
    let replies = Replies { tx, stream: Arc::new(stream.try_clone()?) };
    let newer = crate::agents::newer_build(hello.fingerprint.as_deref(), hello.version.as_deref());
    let caller = Caller {
        quit_only: hello.role == ipc::QUIT_ROLE,
        matching: hello.version.as_deref() == Some(env!("CARGO_PKG_VERSION")) && hello.fingerprint.as_deref() == Some(env!("LUNA_CORE_FP")),
        process: caller,
        window,
        newer,
        coordinator,
    };
    let logins = guest_ui.then(crate::pty::GuestUi::default);
    let result = requests(&mut stream, &replies, started, stop_only, &caller, logins.as_ref());
    if let Some(logins) = logins {
        logins.disconnect();
    }
    if let Some(connection) = &caller.coordinator {
        connection.disconnect();
    }
    WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.id != id);
    result
}

/// Runs the real `serve` on one accepted connection, for the live tests of
/// the peer check (`live.rs`): the test owns the listener, so removing the
/// check from `serve` is seen there. A refused peer returns `Ok(())` before
/// anything is read; one let in goes on to the hello.
#[cfg(test)]
pub(crate) fn serve_for_test(stream: Stream) -> io::Result<()> {
    let slots = Slots::new(STRANGERS);
    serve_mode(stream, slots.take().expect("a slot"), now_ms(), false)
}

/// Where a connection's answers go: its queue, and its end of the connection,
/// closed when an answer cannot be queued so the requests waiting on it fail
/// rather than wait for good.
#[derive(Clone)]
struct Replies {
    tx: Outbox,
    stream: Arc<Stream>,
}

/// Said to a connection let in only to stop the core (`serve`).
const STOP_ONLY: &str = "this connection may only stop the core: it runs as administrator, above the caller";

/// Why `cmd` is not answered on this connection, if it is not. A core run as
/// administrator says who it is and stops, nothing more; to a connection let
/// in below its integrity (`stop_only`) it only stops.
fn turned_away(cmd: &str, stop_only: bool) -> Option<String> {
    if stop_only {
        return (cmd != "shutdown").then(|| STOP_ONLY.to_string());
    }
    crate::elevation::refusal().filter(|_| !matches!(cmd, "info" | "shutdown")).map(String::from)
}

/// Why a core is not to leave on a window's word that it holds only what
/// helpers' turns left (corelink.rs `Verdict::ReplaceLeftOnly`), its hello's
/// count being a look some time ago: a pane, or a helper's turn started since.
const AT_WORK: &str = "the core has a session or a helper in a turn now";

/// A shutdown asked `ifLeftOnly`: looked at again as it is to be made, helper
/// turns closed off under their registry's lock as they are looked at, so none
/// starts between this look and the leaving (`background::close_if_left_only`);
/// panes before and after it, as one opened meanwhile is work too.
fn left_only_now() -> Result<(), String> {
    // A worktree Claude Code is removing counts as a session at work: a
    // replacement would end it half done.
    let at_work = || crate::pty::manager().live_count() > 0 || crate::pty::manager().removals_pending() > 0;
    left_only_given(at_work, crate::background::close_if_left_only, crate::background::Closed::reopen)
}

/// `left_only_now`, with what it looks at and does given.
fn left_only_given<T>(panes: impl Fn() -> bool, close: impl FnOnce() -> Option<T>, reopen: impl FnOnce(T)) -> Result<(), String> {
    if panes() {
        return Err(AT_WORK.into());
    }
    let Some(closed) = close() else { return Err(AT_WORK.into()) };
    if panes() {
        reopen(closed);
        return Err(AT_WORK.into());
    }
    Ok(())
}

/// Who is asking on a connection (`serve`): its process, the window it is
/// if a window's, and whether its hello names a newer build than this core's
/// (`agents::newer_build`).
struct Caller {
    quit_only: bool,
    matching: bool,
    coordinator: Option<coordinator::Connection>,
    process: Option<crate::agents::Window>,
    window: Option<crate::agents::Window>,
    newer: bool,
}

/// The lane a frame of `kind` comes on: a request is a call, a send is sent
/// unanswered. A client sends no other kind (`RES` and `EVENT` are the
/// core's own).
fn frame_lane(kind: u8) -> Option<Lane> {
    match kind {
        ipc::REQ => Some(Lane::Call),
        ipc::SEND => Some(Lane::Send),
        _ => None,
    }
}

/// The lane `cmd` comes on, the protocol's `info` and `shutdown` being
/// calls; None for a name the core does not have.
fn command_lane(cmd: &str) -> Option<Lane> {
    if matches!(cmd, "info" | "shutdown" | "quit_all" | coordinator::COMMAND) || fixture_idle_shutdown(cmd) {
        Some(Lane::Call)
    } else {
        crate::corecmd::lane(cmd)
    }
}

fn explicit_quit(cmd: &str, args: &serde_json::Value) -> bool {
    cmd == "shutdown" && args == &serde_json::json!({"quit":true})
}

#[test]
fn only_an_explicit_quit_can_skip_guest_confirmation() {
    use serde_json::json;
    assert!(explicit_quit("shutdown", &json!({"quit":true})));
    for args in [json!(null), json!({"ifLeftOnly":true}), json!({"quit":true,"ifLeftOnly":true}), json!({"quit":"true"})] {
        assert!(!explicit_quit("shutdown", &args));
    }
    assert!(!explicit_quit("fixture_idle_shutdown", &json!({"quit":true})));
}

fn fixture_idle_shutdown(cmd: &str) -> bool {
    cfg!(all(windows, luna_test)) && cmd == "fixture_idle_shutdown"
}

/// Why `cmd` is not taken on the lane `on`, if it is not: every command
/// comes on its own lane alone (`corecmd::COMMANDS`), so a call sent
/// unanswered never runs on the connection's reader thread, holding up its
/// next frames, and a keystroke is never answered.
fn off_lane(cmd: &str, on: Lane) -> Option<String> {
    match command_lane(cmd) {
        Some(lane) if lane == on => None,
        Some(Lane::Call) => Some(format!("{cmd} is a call, not taken unanswered")),
        Some(Lane::Send) => Some(format!("{cmd} is sent unanswered, not taken as a call")),
        None => Some(format!("the core has no command {cmd}")),
    }
}

fn subscribes(role: &str, guest_ui: bool) -> bool {
    role == "ui" || guest_ui
}

fn requests(
    stream: &mut Stream,
    replies: &Replies,
    started: u64,
    stop_only: bool,
    caller: &Caller,
    logins: Option<&crate::pty::GuestUi>,
) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let attachments = logins.is_some().then(crate::guest_attachment::Connection::new);
    // A frame dropped for its lane is logged once a connection, not once a
    // frame: the next would only say the same.
    let mut off_lane_logged = false;
    let in_turn = InTurn::new(replies, |req, open| {
        crate::corecmd::dispatch_as(&req.cmd, req.args, None, crate::agents::update_call_offs(), None, open)
    });
    while let Some((kind, payload)) = ipc::read_next_frame(stream)? {
        // A frame of a kind no client sends is no client of this core's: the
        // connection ends, as with a frame that does not parse.
        let Some(on) = frame_lane(kind) else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of kind {kind}, which no client sends")));
        };
        let req: Req = serde_json::from_slice(&payload).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let answered = on == Lane::Call;
        if caller.quit_only {
            if !answered || !matches!(req.cmd.as_str(), "quit_all" | "shutdown") {
                return Err(io::Error::other("Only shutdown is available on the Quit connection."));
            }
            if req.cmd == "quit_all" && (!caller.matching || caller.process.is_none() || turned_away(&req.cmd, stop_only).is_some()) {
                answer(replies, req.id, Err(ipc::LOCAL_QUIT_ONLY.into()));
                continue;
            }
        }
        // A peer let in only to stop the core is turned away before anything
        // else is looked at: it learns nothing of the core's commands and
        // has nothing logged.
        if let Some(why) = turned_away(&req.cmd, stop_only).filter(|_| stop_only) {
            if answered {
                answer(replies, req.id, Err(why));
            }
            continue;
        }
        if let Some(why) = off_lane(&req.cmd, on) {
            if answered {
                answer(replies, req.id, Err(why));
            } else if !std::mem::replace(&mut off_lane_logged, true) {
                // A name the core has, or none: the peer's own text stays
                // out of the log.
                let what = if command_lane(&req.cmd).is_some() { why } else { "a command the core does not have".into() };
                crate::log::warn("core", &format!("a frame sent unanswered was dropped: {what}"));
            }
            continue;
        }
        if let Some(why) = turned_away(&req.cmd, stop_only) {
            if answered {
                answer(replies, req.id, Err(why));
            }
            continue;
        }
        match req.cmd.as_str() {
            luna_window::guest_attachment::COMMAND => {
                #[cfg(target_os = "linux")]
                if let Some(connection) = &attachments {
                    let (id, out) = (req.id, replies.clone());
                    if let Err(error) = connection.submit(req.args, move |result| answer(&out, id, result)) {
                        answer(replies, id, Err(error));
                    }
                    continue;
                }
                answer(replies, req.id, Err(crate::corecmd::ATTACHMENT_NEEDS_GUEST_UI.into()));
            }
            "info" => answer(replies, req.id, serde_json::to_value(Welcome::of_this_process(started)).map_err(|e| e.to_string())),
            cmd if matches!(cmd, "shutdown" | "quit_all") || fixture_idle_shutdown(cmd) => {
                let targets = if cmd == "quit_all" {
                    let ids = serde_json::from_value::<Vec<crate::environments::EnvironmentId>>(req.args.clone());
                    match ids {
                        Ok(ids) if (caller.quit_only || caller.coordinator.is_some()) && crate::core_volume::root().is_none() => Some(ids),
                        _ => {
                            answer(replies, req.id, Err("Quit requires a matching This PC window.".into()));
                            continue;
                        }
                    }
                } else {
                    None
                };
                // Answered, as anything refused is, and the connection kept:
                // a window's Quit hears it at once and goes on without the
                // core (corelink.rs `stop_as`). Admitted, it is held until the
                // process ends: no update's stop begins meanwhile.
                let admission = if targets.is_some() { coordinator::quit() } else { coordinator::seal(explicit_quit(cmd, &req.args)) };
                let _work = match admission {
                    Ok(seal) => seal,
                    Err(why) => {
                        answer(replies, req.id, Err(why));
                        continue;
                    }
                };
                let leaving = match crate::agents::admit_shutdown(caller.process, caller.newer) {
                    Ok(leaving) => leaving,
                    Err(why) => {
                        crate::log::warn("core", &format!("a shutdown was refused: {why}"));
                        answer(replies, req.id, Err(why.into()));
                        continue;
                    }
                };
                #[cfg(all(windows, luna_test))]
                if fixture_idle_shutdown(cmd) {
                    if let Err(why) = crate::environments::update::seal_fixture_shutdown() {
                        drop(leaving);
                        answer(replies, req.id, Err(why));
                        continue;
                    }
                }
                if !fixture_idle_shutdown(cmd) && req.args.get("ifLeftOnly").and_then(serde_json::Value::as_bool) == Some(true) {
                    if let Err(why) = left_only_now() {
                        drop(leaving);
                        answer(replies, req.id, Err(why));
                        continue;
                    }
                }
                if let Some(ui) = targets {
                    crate::power::begin_quit();
                    quit_guests(stream, replies, req.id, || crate::environments::monitor::quit_all(&ui));
                    crate::log::info("quit", "Ending This PC sessions after the guest replies.");
                }
                // How many worktree removals the leave waits for
                // (`see_removals_out`), now and again as it begins to wait,
                // when sessions stopped since may have begun one: the window
                // waits as long (corelink.rs `stop_as`).
                let removing = |n: usize| answer(replies, req.id, Ok(serde_json::json!({ "removing": n })));
                removing(crate::pty::manager().removals_pending());
                leave_telling("the window asked it to stop", &removing);
            }
            coordinator::COMMAND => {
                // Private to the native Settings adapter. No generic window
                // command, guest UI or one-shot peer can reach this path.
                if let Some(connection) = caller.coordinator.clone() {
                    let replies = replies.clone();
                    std::thread::spawn(move || answer(&replies, req.id, connection.dispatch(req.args)));
                } else {
                    answer(replies, req.id, Err("Docker environments require a matching This PC window connection.".into()));
                }
            }
            cmd if kind == ipc::SEND => {
                // Nobody waits for the answer to a keystroke.
                let _time = crate::diagnostics::time("inline-command", crate::corecmd::diagnostic_name(cmd));
                let id = if caller.matching && cmd == "write_session" { req.id } else { 0 };
                crate::diagnostics::keys::dispatch(id, || {
                    let _ = crate::corecmd::dispatch(cmd, req.args);
                });
            }
            _ => take_call(req, replies, &in_turn, caller.window, logins),
        }
    }
    Ok(())
}

/// The connection's calls that may wait for the disk and of which only the
/// newest counts (`corecmd::in_turn`): one runs at a time, on a thread beside
/// the keys, and one waits for it. A newer one takes the place of the one that
/// waits, so a disk that hangs holds one thread and one call, however many are
/// sent. Dropped as the connection ends, after which the one that waits is not
/// begun, and the one under way changes nothing (`corecmd::dispatch_as`).
struct InTurn {
    replies: Replies,
    run: fn(Req, &AtomicBool) -> Result<serde_json::Value, String>,
    turn: Arc<Turn>,
}

struct Turn {
    open: AtomicBool,
    calls: Mutex<Calls>,
}

#[derive(Default)]
struct Calls {
    running: bool,
    next: Option<Req>,
}

impl Turn {
    fn calls(&self) -> std::sync::MutexGuard<'_, Calls> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The call to run now, or None, with which this thread's turn is over.
    fn next(&self) -> Option<Req> {
        let mut calls = self.calls();
        let next = calls.next.take();
        calls.running = next.is_some();
        next
    }
}

impl InTurn {
    fn new(replies: &Replies, run: fn(Req, &AtomicBool) -> Result<serde_json::Value, String>) -> InTurn {
        InTurn { replies: replies.clone(), run, turn: Arc::new(Turn { open: true.into(), calls: Mutex::default() }) }
    }

    fn take(&self, req: Req) {
        let mut calls = self.turn.calls();
        // Each is sent on a thread of its own in the window, so an older one
        // may come second (`agents::account_usage`).
        let seq = |req: &Req| req.args.get("seq").and_then(serde_json::Value::as_u64);
        let over = match calls.next.take() {
            Some(waits) if seq(&waits) > seq(&req) => {
                calls.next = Some(waits);
                Some(req)
            }
            waits => {
                calls.next = Some(req);
                waits
            }
        };
        let idle = !std::mem::replace(&mut calls.running, true);
        drop(calls);
        // Taken, as far as its sender goes: what it said, the newer one says.
        if let Some(over) = over {
            answer(&self.replies, over.id, Ok(serde_json::Value::Null));
        }
        if idle {
            let (replies, turn, run) = (self.replies.clone(), self.turn.clone(), self.run);
            std::thread::spawn(move || {
                while let Some(req) = turn.next() {
                    let id = req.id;
                    // A panic is this call's alone: the next has its turn.
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(req, &turn.open)));
                    answer(&replies, id, ran.unwrap_or_else(|_| Err("the call failed; Luna's log says why".into())));
                }
            });
        }
    }
}

impl Drop for InTurn {
    fn drop(&mut self) {
        self.turn.open.store(false, Ordering::SeqCst);
        self.turn.calls().next = None;
    }
}

/// Answers a command asked as a call: among the keys, on the connection's own
/// thread (`corecmd::in_order`), one at a time beside them (`InTurn`), or, as
/// most are, on a thread of its own.
fn take_call(req: Req, replies: &Replies, in_turn: &InTurn, asker: Option<crate::agents::Window>, logins: Option<&crate::pty::GuestUi>) {
    if crate::corecmd::in_order(&req.cmd) {
        let _time = crate::diagnostics::time("inline-command", crate::corecmd::diagnostic_name(&req.cmd));
        answer(replies, req.id, crate::corecmd::dispatch(&req.cmd, req.args));
        return;
    }
    if crate::corecmd::in_turn(&req.cmd) {
        return in_turn.take(req);
    }
    // The window an update's stop is asked on is its asker, if that stop
    // freezes the chats (`agents::freeze_for_update`). The update's call offs
    // are counted here, as the request is read: a call off read after it runs
    // on a thread of its own too, and may get there before the stop freezes,
    // which then refuses (`agents::freeze_for_update`).
    let (replies, call_offs) = (replies.clone(), crate::agents::update_call_offs());
    let logins = logins.cloned();
    std::thread::spawn(move || {
        let open = AtomicBool::new(true);
        answer(&replies, req.id, crate::corecmd::dispatch_as(&req.cmd, req.args, asker, call_offs, logins, &open))
    });
}

/// A disappearing window cannot hold Quit open. Once committed, report
/// a missed flush and finish the stop. Local sessions remain available
/// until every guest has a result, including unconfirmed wind-downs.
fn quit_guests(stream: &Stream, replies: &Replies, id: u64, stop: impl FnOnce() -> Vec<String>) {
    answer(replies, id, Ok(serde_json::json!({"flush":true})));
    let drained = ipc::read_frame_within(&mut Deadline::new(stream, Duration::from_secs(6)), 8);
    if !matches!(drained, Ok((ipc::QUIT_FLUSHED,body)) if body == b"true") {
        crate::log::warn("quit", "The final window writer flush was not confirmed.");
    }
    let lines = stop();
    for line in &lines {
        crate::log::info("quit", line);
    }
    answer(replies, id, Ok(serde_json::json!({"targets":lines})));
}

fn answer(replies: &Replies, id: u64, result: Result<serde_json::Value, String>) {
    let res = match result {
        Ok(ok) => Res { id, ok: Some(ok), err: None },
        Err(err) => Res { id, ok: None, err: Some(err) },
    };
    // An answer too large for a frame is still an answer: the error says why.
    let frame = ipc::encode(ipc::RES, &res)
        .or_else(|e| ipc::encode(ipc::RES, &Res { id, ok: None, err: Some(format!("the answer could not be sent: {e}")) }));
    // A full queue is a window that stopped reading. The answer is lost, and
    // so is the connection: the window hears it end, which fails every call
    // still waiting on it. A queue nobody reads any more is one whose writer
    // has closed the connection already.
    match frame.map(|f| replies.tx.try_send(f)) {
        Ok(Ok(())) | Ok(Err(TrySendError::Disconnected(_))) => {}
        Ok(Err(TrySendError::Full(_))) | Err(_) => {
            crate::log::warn("core", &format!("could not answer request {id}; closing the connection"));
            replies.stream.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A shutdown asked `ifLeftOnly` looks again: a pane before the helpers'
    /// look refuses it untouched, a helper in a turn refuses it, and a pane
    /// opened while the helpers were closed off refuses it and opens them
    /// again. Only with neither does the core leave, its helpers closed.
    #[test]
    fn a_shutdown_if_left_only_looks_again_and_refuses_work() {
        use std::cell::Cell;
        let (closes, reopens) = (Cell::new(0), Cell::new(0));
        let run = |panes: Vec<bool>, at_work: bool| {
            let panes = std::cell::RefCell::new(panes.into_iter());
            left_only_given(
                || panes.borrow_mut().next().unwrap_or(false),
                || {
                    closes.set(closes.get() + 1);
                    (!at_work).then_some(())
                },
                |()| reopens.set(reopens.get() + 1),
            )
        };
        assert_eq!(run(vec![true], false), Err(AT_WORK.into()), "a pane");
        assert_eq!((closes.get(), reopens.get()), (0, 0), "nothing closed for it");
        assert_eq!(run(vec![false], true), Err(AT_WORK.into()), "a helper in a turn");
        assert_eq!((closes.get(), reopens.get()), (1, 0));
        assert_eq!(run(vec![false, true], false), Err(AT_WORK.into()), "a pane opened meanwhile");
        assert_eq!((closes.get(), reopens.get()), (2, 1), "opened again");
        assert_eq!(run(vec![false, false], false), Ok(()));
        assert_eq!((closes.get(), reopens.get()), (3, 1), "closed, to leave");
    }

    /// A helper the last core cut off waits for settings never read, with no
    /// word of a turn cut short meanwhile, and goes on once when they read.
    /// (Its folder is gone: the turn it starts ends at once.)
    #[test]
    fn a_helper_cut_off_waits_for_settings_never_read_and_goes_on_once() {
        use crate::background::{hold_resumes, resume_stopped, resume_waits, turns_for_test};
        use crate::settings::OwnSettings;
        let id = "late-resume";
        let _sweep = crate::agents::test_support::sweep_only(&[id]);
        let own = OwnSettings::new("late-resume", Some(OwnSettings::CUT));
        let resumes = serde_json::json!({ "background": true, "resumeOnRestart": true });
        crate::agents::register(id, crate::provider::Provider::Claude, "C:\\p", "C:\\acc", None, false, resumes);
        crate::background::take_up_for_test(id, "C:\\luna-no-such-folder", 3, &[], None);
        assert_eq!(turns_for_test(id), 4);
        assert_eq!(hold_resumes(), [id]);
        // A shutdown taken back meanwhile asks for them too.
        assert_eq!(resume_stopped(), 0);
        own.remove();
        assert_eq!(resume_stopped(), 0);
        assert!(resume_waits(id), "still to go on");
        assert_eq!(turns_for_test(id), 4, "nothing started");

        own.write("{}");
        settings_read_late();
        let until = Instant::now() + Duration::from_secs(20);
        // It waits no more once the turn has begun, which counts as it ends.
        while (resume_waits(id) || turns_for_test(id) < 5) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!resume_waits(id));
        assert_eq!(turns_for_test(id), 5, "one turn tried");
        crate::background::remove(id);
        crate::agents::forget(id);
    }

    /// A turn that waits in a helper's queue, refused at the gate, starts when
    /// the settings read. (Its folder is gone: the turn ends at once.)
    #[test]
    fn a_queued_turn_goes_on_when_the_settings_read_at_last() {
        use crate::background::{queued_for_test, queued_since_for_test, turns_for_test};
        use crate::settings::OwnSettings;
        let id = "late-queue";
        let _sweep = crate::agents::test_support::sweep_only(&[id]);
        let own = OwnSettings::new("late-queue", Some(OwnSettings::CUT));
        crate::background::take_up_for_test(id, "C:\\luna-no-such-folder", 3, &[], None);
        queued_since_for_test(id, "sent meanwhile");
        let before = turns_for_test(id);
        crate::background::resume_waiting();
        assert_eq!((queued_for_test(id), turns_for_test(id)), (vec!["sent meanwhile".to_owned()], before));
        own.write("{}");
        settings_read_late();
        assert!(queued_for_test(id).is_empty() && turns_for_test(id) > before, "tried");
        crate::background::remove(id);
    }

    /// `run`, whose steps no test can take: the settings are looked at before
    /// anything that goes by them, and what waits for them is held, then done
    /// at once or handed to the watch.
    #[test]
    fn a_core_starts_with_its_settings() {
        let body: Vec<&str> =
            include_str!("coreproc.rs").lines().skip_while(|l| !l.starts_with("fn run(probe: bool)")).take_while(|l| *l != "}").collect();
        let body = body.join("\n");
        let mut from = 0;
        for step in [
            "let settings_read = crate::settings::first_read();",
            "crate::claude::context::refresh_soon();",
            "crate::agents::restore_chats();",
            "crate::background::restore(",
            "crate::hub::start();",
            "crate::agents::init();",
            "if !settings_read {\n            crate::background::hold_resumes();",
            "crate::cli::refresh_periodically();",
            "if settings_read {\n            go_on();\n        } else {\n            crate::settings::watch(settings_read_late);",
            "coordinator::watch();",
        ] {
            assert_eq!(body.matches(step).count(), 1, "{step}");
            let at = body.find(step).unwrap();
            assert!(at >= from, "{step} comes too early");
            from = at;
        }
    }

    /// The pass over the data folder is the lock holder's: a second core at its
    /// start would hold a folder the first one renames.
    #[test]
    fn only_the_core_with_the_lock_goes_over_the_data_folder() {
        let dir = std::env::temp_dir().join(format!("luna-core-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let taken = || std::fs::File::options().write(true).open(dir.join("core.lock")).unwrap().try_lock().is_err();
        let passes = std::cell::RefCell::new(Vec::new());
        let start = || hold_data_dir(|| Ok(dir.clone()), || passes.borrow_mut().push(taken()));

        let first = start().unwrap();
        assert_eq!(*passes.borrow(), [true], "one pass, with the lock held");
        assert!(matches!(start(), Err(Unheld::Taken(std::fs::TryLockError::WouldBlock))));
        assert_eq!(passes.borrow().len(), 1, "none by a core that leaves");
        drop(first);
        assert!(start().is_ok());
        assert_eq!(*passes.borrow(), [true, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `core/` that is refused until the pass took it over: the core starts.
    #[test]
    fn a_core_folder_the_pass_sets_right_keeps_no_core_from_starting() {
        let dir = std::env::temp_dir().join(format!("luna-core-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let passes = std::cell::Cell::new(0);
        let refused_until = |at: u32| {
            passes.set(0);
            let passes = &passes;
            let dir = &dir;
            hold_data_dir(
                move || if passes.get() < at { Err(io::Error::other("it belongs to someone else")) } else { Ok(dir.clone()) },
                || passes.set(passes.get() + 1),
            )
        };
        assert!(refused_until(1).is_ok());
        assert_eq!(passes.get(), 2, "once to open it, once with the lock");
        assert!(matches!(refused_until(9), Err(Unheld::Folder(_))));
        assert_eq!(passes.get(), 1, "one that stays refused is tried once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A window's queue is full past its bytes as well as past its frames;
    /// what the writer has written makes room again.
    #[test]
    fn a_window_queue_is_full_past_its_bytes() {
        let (tx, rx) = Outbox::new(QUEUE);
        let half = (QUEUE_BYTES / 2) as usize;
        assert!(tx.try_send(vec![0; half]).is_ok());
        assert!(tx.try_send(vec![0; half]).is_ok());
        assert!(matches!(tx.try_send(vec![0; 1]), Err(TrySendError::Full(_))));
        let (_, written) = rx.recv().unwrap();
        tx.waiting.release(written.len() as u64);
        assert!(tx.try_send(vec![0; 1]).is_ok());
        let (alone, _rx) = Outbox::new(QUEUE);
        assert!(alone.try_send(vec![0; QUEUE_BYTES as usize + 1]).is_ok(), "one frame alone may be larger");
    }

    /// `hello` on the core's end of a fresh connection to the endpoint, the
    /// client side of which `client` drives; what `hello` made of it, and how
    /// long that took.
    fn hello_from(within: Duration, client: impl FnOnce(Stream) + Send + 'static) -> (io::Result<(u64, Hello)>, Duration) {
        let (_listener, c, server) = crate::endpoint::tests::pair();
        let peer = std::thread::spawn(move || client(c));
        let slots = Slots::new(1);
        let begun = Instant::now();
        let got = hello(&server, slots.take().unwrap(), within);
        let took = begun.elapsed();
        assert_eq!(slots.taken(), 0, "the stranger's slot is given back");
        drop(server);
        let _ = peer.join();
        (got, took)
    }

    fn hello_req() -> Req {
        let args = serde_json::json!({ "proto": ipc::PROTO, "role": "ctl" });
        Req { id: 7, cmd: "hello".into(), args }
    }

    #[test]
    fn a_hello_is_let_in() {
        let (got, _) = hello_from(HELLO_DEADLINE, |mut c| ipc::send(&mut c, ipc::REQ, &hello_req()).unwrap());
        let (id, h) = got.unwrap();
        assert_eq!((id, h.role.as_str(), h.proto), (7, "ctl", ipc::PROTO));
    }

    #[test]
    fn anything_but_a_hello_first_gets_nothing() {
        let (got, _) = hello_from(HELLO_DEADLINE, |mut c| {
            ipc::send(&mut c, ipc::REQ, &Req { id: 1, cmd: "info".into(), args: serde_json::json!({}) }).unwrap();
            // Nothing comes back before the core closes the connection.
            c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut out = Vec::new();
            let _ = c.read_to_end(&mut out);
            assert!(out.is_empty());
        });
        assert_eq!(got.err().unwrap().kind(), io::ErrorKind::InvalidData, "a request before the hello");
        let (got, _) = hello_from(HELLO_DEADLINE, |mut c| {
            ipc::send(&mut c, ipc::REQ, &Req { id: 1, cmd: "hello".into(), args: serde_json::json!({ "role": 3 }) }).unwrap()
        });
        assert_eq!(got.err().unwrap().kind(), io::ErrorKind::InvalidData, "a hello of the wrong shape");
        let (got, _) = hello_from(HELLO_DEADLINE, |mut c| ipc::send(&mut c, ipc::EVENT, &hello_req()).unwrap());
        assert_eq!(got.err().unwrap().kind(), io::ErrorKind::InvalidData, "a hello in a frame of the wrong kind");
    }

    #[test]
    fn an_oversized_or_truncated_hello_is_refused() {
        // A frame claiming a megabyte: refused on its length, before any of it is read.
        let (got, took) = hello_from(HELLO_DEADLINE, |mut c| {
            c.write_all(&(1u32 << 20).to_le_bytes()).unwrap();
            c.write_all(&[ipc::REQ]).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        assert_eq!(got.err().unwrap().kind(), io::ErrorKind::InvalidData);
        assert!(took < Duration::from_secs(2), "{took:?}");
        // Half a frame, then the connection closed.
        let (got, _) = hello_from(HELLO_DEADLINE, |mut c| {
            let frame = ipc::encode(ipc::REQ, &hello_req()).unwrap();
            c.write_all(&frame[..frame.len() / 2]).unwrap();
        });
        assert_eq!(got.err().unwrap().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_silent_or_trickling_stranger_is_let_go_at_the_deadline() {
        let within = Duration::from_millis(300);
        let (got, took) = hello_from(within, |_c| std::thread::sleep(Duration::from_millis(1500)));
        assert!(got.is_err());
        assert!(took < Duration::from_secs(1), "{took:?}");
        let (got, took) = hello_from(within, |mut c| {
            let frame = ipc::encode(ipc::REQ, &hello_req()).unwrap();
            for b in frame {
                if c.write_all(&[b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        assert!(got.is_err());
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    #[test]
    fn ordinary_hello_cannot_claim_control_or_legacy_guest_maintenance() {
        for role in ["guest-control", "environment-maintenance"] {
            let (_listener, mut client, server) = crate::endpoint::tests::pair();
            let core = std::thread::spawn(move || serve_for_test(server));
            let args = serde_json::json!({ "proto": ipc::PROTO, "role": role });
            ipc::send(&mut client, ipc::REQ, &Req { id: 1, cmd: "hello".into(), args }).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            assert!(ipc::read_frame(&mut client).is_err());
            assert!(core.join().unwrap().is_ok());
        }
    }

    /// The whole of `serve` for a plain client of this user's: let in, its
    /// hello answered with who the core is. A hello of another protocol (a
    /// window of Luna 0.11, if one got this far) is told so and let go.
    #[test]
    fn serve_welcomes_a_hello_and_names_a_protocol_it_does_not_speak() {
        for (proto, welcomed) in [(ipc::PROTO, true), (1, false)] {
            let (_listener, mut c, server) = crate::endpoint::tests::pair();
            let core = std::thread::spawn(move || serve_for_test(server));
            let args = serde_json::json!({ "proto": proto, "role": "ctl" });
            ipc::send(&mut c, ipc::REQ, &Req { id: 3, cmd: "hello".into(), args }).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let res: Res = ipc::recv(&mut c, ipc::RES).expect("an answer");
            assert_eq!(res.id, 3);
            if welcomed {
                let core: Welcome = serde_json::from_value(res.ok.expect("welcomed")).unwrap();
                assert_eq!(core.pid, std::process::id());
            } else {
                assert!(res.err.is_some_and(|e| e.contains("protocol 2 spoken here, 1 asked for")));
            }
            drop(c);
            let _ = core.join();
        }
    }

    /// What `requests` answers `cmd` with, in a core whose refusal
    /// (elevation.rs) is `why`.
    fn answered(why: Option<&'static str>, cmd: &str) -> Res {
        answered_on(why, cmd, false)
    }

    /// The same on a connection let in only to stop the core when `stop_only`.
    fn answered_on(why: Option<&'static str>, cmd: &str, stop_only: bool) -> Res {
        let (_listener, mut c, mut stream) = crate::endpoint::tests::pair();
        let cmd = cmd.to_string();
        // The request, then the end of the connection, which ends `requests`.
        let peer = std::thread::spawn(move || {
            ipc::send(&mut c, ipc::REQ, &Req { id: 9, cmd, args: serde_json::Value::Null }).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        let (tx, rx) = Outbox::new(4);
        let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
        crate::elevation::refuse_here(why);
        let caller = Caller { quit_only: false, matching: false, process: None, window: None, newer: false, coordinator: None };
        let _ = requests(&mut stream, &replies, 0, stop_only, &caller, None);
        crate::elevation::refuse_here(None);
        peer.join().unwrap();
        let (_, frame) = rx.recv_timeout(Duration::from_secs(10)).expect("an answer");
        let (_, payload) = ipc::read_frame(&mut io::Cursor::new(frame)).unwrap();
        serde_json::from_slice(&payload).unwrap()
    }

    #[test]
    fn quit_endpoint_offers_local_shutdown_only_for_restricted_peers() {
        for (stop_only, elevated, missing_peer) in [(true, None, false), (false, Some("elevated"), false), (false, None, true)] {
            let (_listener, mut client, mut stream) = crate::endpoint::tests::pair();
            let (tx, rx) = Outbox::new(2);
            let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
            let caller = Caller {
                process: (!missing_peer).then(|| crate::agents::Window::of(std::process::id())),
                quit_only: true,
                matching: true,
                window: None,
                newer: false,
                coordinator: None,
            };
            for cmd in ["quit_all", "info"] {
                ipc::send(&mut client, ipc::REQ, &Req { id: 7, cmd: cmd.into(), args: serde_json::Value::Null }).unwrap();
            }
            crate::elevation::refuse_here(elevated);
            let rejected = requests(&mut stream, &replies, 0, stop_only, &caller, None);
            crate::elevation::refuse_here(None);
            assert!(rejected.is_err(), "even info must be refused");
            let (_, frame) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            let reply: Res = ipc::recv(&mut io::Cursor::new(frame), ipc::RES).unwrap();
            assert_eq!(reply.err.as_deref(), Some(ipc::LOCAL_QUIT_ONLY));
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn one_shot_quit_does_not_consume_held_window_frames() {
        assert!(!subscribes(ipc::QUIT_ROLE, false));
        assert!(subscribes("ui", false));
        assert!(subscribes("guest-ui", true));
    }

    #[test]
    fn quit_flushes_before_guest_stops_and_reports_before_local_exit() {
        let (_listener, mut client, stream) = crate::endpoint::tests::pair();
        let (tx, rx) = Outbox::new(4);
        let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
        let flushed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&flushed);
        let window = std::thread::spawn(move || {
            let (_, frame) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            let res: Res = ipc::recv(&mut io::Cursor::new(frame), ipc::RES).unwrap();
            assert_eq!(res.ok.unwrap()["flush"], true);
            flag.store(true, Ordering::SeqCst);
            ipc::send(&mut client, ipc::QUIT_FLUSHED, &true).unwrap();
            rx
        });
        quit_guests(&stream, &replies, 2, || {
            assert!(flushed.load(Ordering::SeqCst));
            vec!["a: sessions ended".into(), "b: not confirmed".into()]
        });
        let (_, result) = window.join().unwrap().try_recv().unwrap();
        let res: Res = ipc::recv(&mut io::Cursor::new(result), ipc::RES).unwrap();
        assert_eq!(res.ok.unwrap()["targets"], serde_json::json!(["a: sessions ended", "b: not confirmed"]));
    }

    #[test]
    fn coordinator_endpoint_refuses_non_ui_guest_ui_stop_only_and_other_releases() {
        for (role, stop_only, version) in [
            ("ctl", false, env!("CARGO_PKG_VERSION")),
            ("guest-ui", false, env!("CARGO_PKG_VERSION")),
            ("ui", true, env!("CARGO_PKG_VERSION")),
            ("ui", false, "0.0.0"),
        ] {
            let (_listener, mut client, mut stream) = crate::endpoint::tests::pair();
            let peer = std::thread::spawn(move || {
                let mut first = hello_req();
                first.args = serde_json::json!({"proto":ipc::PROTO,"role":role,"fingerprint":env!("LUNA_CORE_FP"),"version":version});
                ipc::send(&mut client, ipc::REQ, &first).unwrap();
                let call = Req { id: 8, cmd: coordinator::COMMAND.into(), args: serde_json::json!({"op":"List"}) };
                ipc::send(&mut client, ipc::REQ, &call).unwrap();
                let quit = Req { id: 9, cmd: "quit_all".into(), args: serde_json::json!([]) };
                ipc::send(&mut client, ipc::REQ, &quit).unwrap();
                std::thread::sleep(Duration::from_millis(200));
            });
            let slots = Slots::new(1);
            let (_, hello) = hello(&stream, slots.take().unwrap(), HELLO_DEADLINE).unwrap();
            // Even grant guest-ui an accepted window here. Its role must
            // still exclude host coordination.
            let process = Some(crate::agents::Window::of(std::process::id()));
            let window = process.filter(|_| role != "ctl" && !stop_only);
            let coordinator = coordinator::Connection::admitted(&hello, window.is_some());
            let caller = Caller { quit_only: false, matching: false, process, window, newer: false, coordinator };
            let (tx, rx) = Outbox::new(4);
            let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
            assert!(caller.coordinator.is_none());
            let _ = requests(&mut stream, &replies, 0, stop_only, &caller, None);
            peer.join().unwrap();
            for id in [8, 9] {
                let (_, frame) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                let res: Res = ipc::recv(&mut io::Cursor::new(frame), ipc::RES).unwrap();
                assert_eq!(res.id, id);
                assert!(
                    res.err.unwrap().contains(if stop_only {
                        STOP_ONLY
                    } else {
                        crate::elevation::refusal().unwrap_or("matching This PC")
                    }),
                    "{role}"
                );
            }
        }
    }

    /// Every command is taken on its own lane and on no other: the window's
    /// as `corecmd::COMMANDS` has them, the protocol's `info` and `shutdown`
    /// as calls, and one the core does not have on neither.
    #[test]
    fn each_command_is_taken_on_its_own_lane_alone() {
        use crate::corecmd::COMMANDS;
        let other = |lane: Lane| if lane == Lane::Send { Lane::Call } else { Lane::Send };
        for &(cmd, lane) in COMMANDS.iter().chain([("info", Lane::Call), ("shutdown", Lane::Call)].iter()) {
            assert_eq!(off_lane(cmd, lane), None, "{cmd} on its lane");
            assert!(off_lane(cmd, other(lane)).is_some(), "{cmd} on the other lane");
        }
        assert_eq!(command_lane("fixture_idle_shutdown"), cfg!(all(windows, luna_test)).then_some(Lane::Call));
        assert!(off_lane("fixture_idle_shutdown", Lane::Send).is_some());
        for k in [ipc::REQ, ipc::SEND] {
            let on = frame_lane(k).unwrap();
            assert!(off_lane("nope", on).is_some_and(|why| why.contains("no command")));
            assert!(off_lane("hello", on).is_some(), "the hello comes first, and once");
        }
        for k in [ipc::RES, ipc::EVENT, 0, 4, 6, 255] {
            assert_eq!(frame_lane(k), None, "kind {k}");
        }
    }

    /// A frame of a kind no client sends (the core's own `RES` and `EVENT`,
    /// or one the protocol does not have) ends the connection, unanswered:
    /// it never reaches a command.
    #[test]
    fn a_frame_of_a_kind_no_client_sends_ends_the_connection() {
        for kind in [ipc::RES, ipc::EVENT, 9] {
            let (_listener, mut c, mut stream) = crate::endpoint::tests::pair();
            let peer = std::thread::spawn(move || {
                let req = Req { id: 4, cmd: "power_state".into(), args: serde_json::Value::Null };
                ipc::send(&mut c, kind, &req).unwrap();
                std::thread::sleep(Duration::from_millis(200));
            });
            let (tx, rx) = Outbox::new(4);
            let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
            let caller = Caller { quit_only: false, matching: false, process: None, window: None, newer: false, coordinator: None };
            let ended = requests(&mut stream, &replies, 0, false, &caller, None).unwrap_err();
            assert_eq!(ended.kind(), io::ErrorKind::InvalidData, "kind {kind}");
            peer.join().unwrap();
            assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "kind {kind} was answered");
        }
    }

    /// On a connection, a call sent unanswered and the protocol's `shutdown`
    /// sent so are dropped, never run (a shutdown run would leave, which
    /// panics in a test), and a keystroke asked as a call is answered with
    /// why: the connection's next frames are read and answered as ever.
    #[test]
    fn a_frame_on_the_wrong_lane_is_dropped_or_answered_with_why() {
        let (_listener, mut c, mut stream) = crate::endpoint::tests::pair();
        let peer = std::thread::spawn(move || {
            let req = |id: u64, cmd: &str| Req { id, cmd: cmd.into(), args: serde_json::Value::Null };
            ipc::send(&mut c, ipc::SEND, &req(0, "kill_session")).unwrap();
            ipc::send(&mut c, ipc::SEND, &req(0, "shutdown")).unwrap();
            ipc::send(&mut c, ipc::REQ, &req(8, "write_session")).unwrap();
            ipc::send(&mut c, ipc::REQ, &req(9, "session_modes")).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        let (tx, rx) = Outbox::new(8);
        let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
        let caller = Caller { quit_only: false, matching: false, process: None, window: None, newer: false, coordinator: None };
        let _ = requests(&mut stream, &replies, 0, false, &caller, None);
        peer.join().unwrap();
        let mut answers = Vec::new();
        while let Ok((_, frame)) = rx.recv_timeout(Duration::from_millis(500)) {
            let (_, payload) = ipc::read_frame(&mut io::Cursor::new(frame)).unwrap();
            answers.push(serde_json::from_slice::<Res>(&payload).unwrap());
        }
        let ids: Vec<u64> = answers.iter().map(|r| r.id).collect();
        assert_eq!(ids, [8, 9], "the frames sent unanswered got none");
        assert!(answers[0].err.as_deref().is_some_and(|e| e.contains("not taken as a call")), "{:?}", answers[0].err);
        // Turned away by the elevated core's own rule where the tests run
        // elevated, else read as a call: either way answered.
        assert!(answers[1].err.as_deref().is_none_or(|e| e.contains("bad arguments") || crate::elevation::refusal().is_some()));
    }

    /// A usage call whose disk hangs holds up nothing else the connection is
    /// sent, and only the newest of those sent after it waits, whichever came
    /// last: the others are answered at once and never run. Once the
    /// connection has ended, the one under way knows, and the one that waits is
    /// gone. Asked past `requests`, which turns every call away where the tests
    /// run elevated.
    #[test]
    fn a_usage_call_that_hangs_holds_up_nothing_and_only_the_newest_waits_for_it() {
        static DISK: Mutex<()> = Mutex::new(());
        static BEGUN: AtomicU64 = AtomicU64::new(0);
        static RAN: Mutex<Vec<(u64, bool)>> = Mutex::new(Vec::new());
        for gone in [false, true] {
            BEGUN.store(0, Ordering::SeqCst);
            let busy = DISK.lock().unwrap();
            let (_listener, _c, stream) = crate::endpoint::tests::pair();
            let (tx, rx) = Outbox::new(16);
            let replies = Replies { tx, stream: Arc::new(stream) };
            let in_turn = InTurn::new(&replies, |req, open| {
                BEGUN.fetch_add(1, Ordering::SeqCst);
                drop(DISK.lock().unwrap());
                RAN.lock().unwrap().push((req.id, open.load(Ordering::SeqCst)));
                if req.id == 1 {
                    std::panic::resume_unwind(Box::new("a panic is its own call's alone"));
                }
                Ok(serde_json::Value::Null)
            });
            let call = |id, cmd: &str, args| take_call(Req { id, cmd: cmd.into(), args }, &replies, &in_turn, None, None);
            let usage = |id, seq: u64| call(id, "account_usage", serde_json::json!({ "usage": {}, "seq": seq }));
            let next = |within| {
                let (_, frame) = rx.recv_timeout(within).ok()?;
                let (_, payload) = ipc::read_frame(&mut io::Cursor::new(frame)).unwrap();
                let res = serde_json::from_slice::<Res>(&payload).unwrap();
                Some((res.id, res.err.is_none()))
            };
            const SOON: Duration = Duration::from_secs(20);
            usage(1, 1);
            let until = Instant::now() + SOON;
            while BEGUN.load(Ordering::SeqCst) == 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            call(2, "power_state", serde_json::Value::Null);
            assert_eq!(next(SOON), Some((2, true)), "the power state waits for the accounts");
            call(3, "session_modes", serde_json::json!({ "id": "no-such-session" }));
            assert_eq!(next(SOON), Some((3, true)));
            usage(4, 2);
            usage(5, 4);
            assert_eq!(next(SOON), Some((4, true)), "a newer one took its place");
            usage(6, 3);
            assert_eq!(next(SOON), Some((6, true)), "older than the one that waits");
            let turn = in_turn.turn.clone();
            if gone {
                drop(in_turn);
                assert!(turn.calls().next.is_none(), "kept for a window that is gone");
            }
            drop(busy);
            assert_eq!(next(SOON), Some((1, false)));
            assert_eq!(next(if gone { Duration::from_millis(200) } else { SOON }), (!gone).then_some((5, true)));
            let ran = std::mem::take(&mut *RAN.lock().unwrap());
            assert_eq!(ran, [(1, !gone), (5, true)][..if gone { 1 } else { 2 }]);
        }
    }

    /// What `requests` answers a `shutdown` asked by `caller` with, and
    /// whether the core left (`leave`, which panics in a test).
    fn shutdown_asked_by(caller: Caller) -> (Res, bool) {
        let (_listener, mut c, mut stream) = crate::endpoint::tests::pair();
        let peer = std::thread::spawn(move || {
            ipc::send(&mut c, ipc::REQ, &Req { id: 9, cmd: "shutdown".into(), args: serde_json::Value::Null }).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        let (tx, rx) = Outbox::new(4);
        let replies = Replies { tx, stream: Arc::new(stream.try_clone().unwrap()) };
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| requests(&mut stream, &replies, 0, false, &caller, None)));
        let left = ran.is_err_and(|e| e.downcast_ref::<String>().is_some_and(|m| m.starts_with(LEFT)));
        peer.join().unwrap();
        let (_, frame) = rx.recv_timeout(Duration::from_secs(10)).expect("an answer");
        let (_, payload) = ipc::read_frame(&mut io::Cursor::new(frame)).unwrap();
        (serde_json::from_slice(&payload).unwrap(), left)
    }

    /// A core held for an update answers another caller's `shutdown` with
    /// an error it can read, keeps the connection and stays; it stops for
    /// the window that froze it, for a newer build, and for anyone once the
    /// update is called off, answering first.
    #[test]
    fn a_shutdown_while_an_update_holds_the_core_is_answered_and_the_core_stays() {
        let _alone = crate::agents::stops_for_test();
        let asker = crate::agents::Window { pid: 4242, created_ms: Some(7) };
        let other = crate::agents::Window { pid: 4343, created_ms: Some(8) };
        let by = |process: Option<crate::agents::Window>, newer: bool| Caller {
            quit_only: false,
            matching: false,
            process,
            window: process,
            newer,
            coordinator: None,
        };
        drop(crate::agents::freeze_for_update(Some(asker), crate::agents::update_call_offs()).unwrap());
        for caller in [by(Some(other), false), by(None, false)] {
            let (res, left) = shutdown_asked_by(caller);
            assert!(!left, "the core stays");
            assert!(res.err.is_some_and(|e| e.contains("held for an update")));
        }
        for caller in [by(Some(asker), false), by(Some(other), true)] {
            let (res, left) = shutdown_asked_by(caller);
            assert!(left && res.err.is_none(), "answered, then it leaves");
        }
        crate::agents::call_off_update();
        let (res, left) = shutdown_asked_by(by(Some(other), false));
        assert!(left && res.err.is_none(), "anyone's once the update is off");
    }

    /// The uninstaller removes the core's folder only where `--stop-core`
    /// says no core runs: a core held for an update refuses it, and without
    /// its `core.json` no window would find it.
    #[test]
    fn the_uninstaller_keeps_the_folder_of_a_core_still_running() {
        let hooks = include_str!("../windows/hooks.nsh");
        let after = &hooks[hooks.find("--stop-core'").expect("the uninstaller stops the core")..];
        let checked = after.find("${If} $0 == 0").expect("its exit code checked");
        let refused = after.find("A Luna core is still running").expect("the running core is left alone");
        for removal in [r#"!insertmacro LunaRemove "un." "$INSTDIR\core""#, r#"StrCpy $R0 "core""#] {
            let cleanup = after.find(removal).expect("the core copies go");
            assert!(checked < cleanup && cleanup < refused);
        }
    }

    /// `--hooks-left` is asked before Luna is closed or anything removed, and
    /// an update asks nothing (library/hooks).
    #[test]
    fn the_uninstaller_asks_about_the_librarys_hooks_first() {
        let installer = include_str!("../windows/installer.nsi");
        let section = &installer[installer.find("Section Uninstall").unwrap()..];
        let asked = section.find("Call un.LunaHooksLeft").expect("the question");
        assert!(asked < section.find("Call un.LunaCheckIfRunning").unwrap());
        let hooks = include_str!("../windows/hooks.nsh").replace("\r\n", "\n");
        assert!(hooks.contains(&format!("!define LUNA_HOOKS_LEFT {}\n", crate::library::HOOKS_LEFT)));
        for path in [r"$INSTDIR\library-hooks", r"$LOCALAPPDATA\${LOCALDIR}\library-hooks"] {
            assert!(hooks.contains(path), "{path}");
        }
        let asks = &hooks[hooks.find("Function un.LunaHooksLeft").unwrap()..];
        assert!(asks.find("$UpdateMode = 1").unwrap() < asks.find("--hooks-left").unwrap());
        assert!(asks.contains("MB_OKCANCEL|MB_DEFBUTTON2"), "Enter goes the way back");
        // Where the folder may be another Luna's, so may the hooks: no word
        // to take them out as this one's, nor of the folder as its own.
        let unproven = &asks[asks.find("${AndIf} $LunaLocalOurs <> 1").expect("whose the folder is")..];
        assert!(asks.find("Call un.LunaFindData").unwrap() < asks.find("$LunaLocalOurs").unwrap());
        let said = &unproven[..unproven.find("${Else}").unwrap()];
        assert!(said.contains("Another Luna may use them too.") && !said.contains("If you delete $1"));
    }

    #[test]
    fn a_core_run_as_administrator_says_who_it_is_and_does_nothing_else() {
        // Elevated itself (CI's runners and containers), the test process is
        // refused for its own reason before any it adds.
        let why = crate::elevation::refusal().unwrap_or(crate::elevation::ADMIN);
        if crate::elevation::refusal().is_none() {
            assert!(answered(None, "power_state").err.is_none(), "answered as ever when not elevated");
        }
        assert_eq!(answered(Some(why), "power_state").err.as_deref(), Some(why));
        assert_eq!(answered(Some(why), "ensure_claude_session").err.as_deref(), Some(why));
        assert_eq!(answered(Some(why), "background_helpers").err.as_deref(), Some(why));
        let core: Welcome = serde_json::from_value(answered(Some(why), "info").ok.expect("info is answered")).unwrap();
        assert_eq!(core.refused.as_deref(), Some(why), "and says why");
    }

    #[test]
    fn a_window_let_in_below_an_elevated_core_may_stop_it_and_nothing_else() {
        let why = crate::elevation::refusal().unwrap_or(crate::elevation::ADMIN);
        // Not even who it is: only the stop goes through. (Its answer ends this
        // process, so the stop itself is checked before `requests` acts on it.)
        for cmd in ["info", "power_state", "ensure_claude_session", "background_helpers"] {
            assert_eq!(answered_on(Some(why), cmd, true).err.as_deref(), Some(STOP_ONLY), "{cmd}");
            assert_eq!(turned_away(cmd, true).as_deref(), Some(STOP_ONLY), "{cmd}");
        }
        // Before its lane is looked at: the peer learns nothing of the core's
        // commands.
        for cmd in ["write_session", "nope"] {
            assert_eq!(answered_on(Some(why), cmd, true).err.as_deref(), Some(STOP_ONLY), "{cmd}");
        }
        assert_eq!(turned_away("shutdown", true), None, "the stop is answered");
        // On a connection with the full way in, a refusing core's own rule.
        refuse_here_for(why, || {
            assert_eq!(turned_away("shutdown", false), None);
            assert_eq!(turned_away("info", false), None);
            assert_eq!(turned_away("power_state", false).as_deref(), Some(why));
        });
    }

    fn refuse_here_for(why: &'static str, f: impl FnOnce()) {
        crate::elevation::refuse_here(Some(why));
        f();
        crate::elevation::refuse_here(None);
    }

    /// What build.rs leaves beside the exe, read when this build was compiled:
    /// the file the release publishes in `latest.json` without running the exe.
    const LEFT_BESIDE_THE_EXE: &str = include_str!(env!("LUNA_CORE_FP_FILE"));

    #[test]
    fn the_flag_reports_the_fingerprint_left_beside_the_exe() {
        let dir = crate::paths::data_dir().join("coreproc-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("core-fingerprint.txt");
        write_fingerprint(&file).unwrap();
        let reported = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(reported, LEFT_BESIDE_THE_EXE);
        assert!(reported.len() == 16 && reported.bytes().all(|b| b.is_ascii_hexdigit()), "{reported:?}");
    }
}
