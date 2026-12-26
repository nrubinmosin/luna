//! The window's line to the core (coreproc.rs): find the one running for this
//! data dir or start it, say hello, and hold the connection for as long as
//! the window lives. Everything the window asks of the sessions goes down it
//! (`request`, `core_send`), only the commands `corecmd::COMMANDS` lists for
//! it, and everything the sessions send the window comes up it and on to the
//! window (emit.rs).
//!
//! A core of another build is never worked with. One with no session running
//! is asked to stop and replaced at once as the window starts; one with
//! sessions, or met after a restart, is left alone until the user says to
//! restart it, which stops them (they resume after).
//! A core of protocol 1 (Luna 0.11 and before, v1.rs) is always such a one,
//! reached the old way only to ask that much.
//!
//! Nor is a core run as administrator, whose CLIs would run so too
//! (elevation.rs): one with no session is replaced, one with sessions waits
//! for a restart. A window that is itself elevated starts the core with the
//! desktop shell's ordinary token, and where there is none starts no core.

mod guest;
pub(crate) mod transport;
mod v1;
#[cfg(test)]
pub(crate) use guest::unusable;
pub(crate) use guest::{Attachment, GuestLink, INVALID_REPLY};

use crate::backlog::Backlog;
use crate::corecmd;
use crate::endpoint::Stream;
use crate::ipc::{self, Discovery, Event, Found, Hello, Req, Res, Welcome};
use luna_window::desktop::{CoreId, CORE_CHANGED};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// How long a core just started gets to write its `core.json`.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long a core asked to stop gets: its sessions' grace and then some.
const STOP_WAIT: Duration = Duration::from_secs(30);
/// How long a connect to a core's endpoint gets.
const CONNECT_WAIT: Duration = Duration::from_secs(2);
/// How long a core gets to answer a hello.
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// What a core that would not stop in `STOP_WAIT` is allowed for its kill
/// (`pty::kill_tree`, its whole tree, which gives `taskkill` 5 s).
const KILL_SLACK: Duration = Duration::from_secs(5);
/// How long a request waits for a core while one is found or started, and
/// while the one running is replaced (a restart, or another build's after an
/// update): a budget for a hello to the old one, its stop and kill, the new
/// one's start and a hello to it, 7 + 30 + 5 + 10 + 7 = 59 s. Not a bound:
/// each step's timeout is per read or per call (a hello's answer read in
/// frames, a launch), so a slow replacement can take longer, and a request
/// waiting then fails as with no core. The old core's stop asks its sessions to
/// quit within `pty::GRACE` (10 s) inside `STOP_WAIT`; an update's
/// `stop_all_sessions` runs in the old window before the install, outside
/// this wait.
const LINK_WAIT: Duration = Duration::from_secs(
    2 * (CONNECT_WAIT.as_secs() + HELLO_WAIT.as_secs()) + STOP_WAIT.as_secs() + KILL_SLACK.as_secs() + START_WAIT.as_secs(),
);

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    /// starting | up | down | mismatch | elevated
    pub state: &'static str,
    pub core: Option<Welcome>,
    pub error: Option<String>,
    /// One more with every state set (`set`): the native window tells a
    /// state that came late, after a newer one, by it, and a restart asked
    /// for a state that has moved on since (`core_restart`). The page reads
    /// no further than `state`, `core` and `error`.
    pub revision: u64,
    /// `down`, and the last core this window met has exited for certain
    /// (`Known::gone`): what was in its memory alone went with it.
    pub gone: bool,
}

type Close = Box<dyn FnOnce() + Send>;

/// The connection in use: its writing end and the requests waiting on it.
/// `pending` is None once the connection has ended: a request let in after
/// the last of them heard so would wait for an answer nothing can bring.
///
/// Frames go out through `out` to one thread of the connection's own
/// (`writer`), in the order they were handed over. A write blocks while the
/// core is not reading, and `core_send` runs on the window's main thread:
/// writing there itself, under a lock that request threads held through
/// their own writes, it held the window up behind them.
///
/// What waits to be written is bounded by its bytes (`OUT_MAX`): past that a
/// frame is refused with an error, and so is every one after it until the
/// writer has caught up with all of them, so the frames that do go out keep
/// the order they were handed over in with no gap between them.
struct Conn {
    target: luna_window::identity::Target,
    incarnation: Option<String>,
    serial: u64,
    out: std::sync::mpsc::SyncSender<Vec<u8>>,
    backlog: Arc<Backlog>,
    /// Bytes past which frames are refused (`OUT_MAX`).
    max: usize,
    pending: Mutex<Option<HashMap<luna_window::identity::Qualified<u64>, Sender<Result<Value, String>>>>>,
    /// The core at its other end, as its hello said: what an update's stop
    /// answers with and its install is held to (`stop_all_sessions`,
    /// `hold_for_install`).
    core: Option<CoreId>,
    same_release: bool,
    close: Mutex<Option<Close>>,
    diagnostic_end: OnceLock<&'static str>,
    stopping: AtomicBool,
}

/// How many bytes of frames may wait for the writer: keystrokes and a paste
/// or two, many times over, where a core that has stopped reading would
/// otherwise have the window hold whatever is typed at it.
const OUT_MAX: usize = 8 * 1024 * 1024;

impl Conn {
    /// A connection to `core` writing to `stream` from a thread of its own.
    #[cfg(test)]
    fn over(stream: impl Write + Send + 'static, core: Option<CoreId>) -> Arc<Conn> {
        Self::over_bounded(stream, OUT_MAX, core)
    }

    /// `over`, refusing past `max` bytes waiting.
    #[cfg(test)]
    fn over_bounded(stream: impl Write + Send + 'static, max: usize, core: Option<CoreId>) -> Arc<Conn> {
        Self::on_target(stream, max, core, Default::default(), None, false)
    }

    fn key(&self, id: u64) -> luna_window::identity::Qualified<u64> {
        luna_window::identity::Qualified(self.target.clone(), id)
    }

    fn on_target(
        stream: impl Write + Send + 'static,
        max: usize,
        core: Option<CoreId>,
        target: luna_window::identity::Target,
        incarnation: Option<String>,
        same_release: bool,
    ) -> Arc<Conn> {
        static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);
        Arc::new_cyclic(|conn| {
            let (out, frames) = std::sync::mpsc::sync_channel(1024);
            let backlog = Arc::new(Backlog::default());
            let (conn, written) = (std::sync::Weak::clone(conn), Arc::clone(&backlog));
            let spawned = std::thread::Builder::new().name("luna-core-writer".into()).spawn(move || writer(stream, frames, conn, &written));
            if let Err(e) = spawned {
                // No writer: every frame handed over is refused, as to a
                // core that cannot be reached.
                crate::log::error("core", &format!("cannot start the connection's writer: {e}"));
            }
            Conn {
                target,
                incarnation,
                serial: NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed),
                out,
                backlog,
                pending: Mutex::new(Some(HashMap::new())),
                max,
                core,
                same_release,
                close: Mutex::new(None),
                diagnostic_end: OnceLock::new(),
                stopping: AtomicBool::new(false),
            }
        })
    }

    /// Hands a frame to the writer; Err once it has stopped, and while what
    /// waits for it is over its bound (`Backlog`). One frame alone may be
    /// larger than the bound.
    fn send(&self, frame: Vec<u8>) -> Result<(), String> {
        let len = frame.len() as u64;
        if let Err(refused) = self.backlog.reserve_in_order(len, self.max as u64) {
            let kb = refused.waiting / 1024;
            if refused.first {
                crate::log::warn("core", &format!("the core is not taking input: {kb} KB waiting to be written; refusing more"));
            }
            return Err(format!("the core is not taking input: {kb} KB waiting to be written"));
        }
        self.out.try_send(frame).map_err(|e| {
            self.backlog.release(len);
            match e {
                std::sync::mpsc::TrySendError::Full(_) => {
                    crate::diagnostics::record("link-input-full", "connection-frame-limit", 1);
                    "too many frames waiting for the core".into()
                }
                std::sync::mpsc::TrySendError::Disconnected(_) => "the core is not reachable".into(),
            }
        })
    }

    fn close(&self) {
        self.fail_pending("the core attachment ended");
        if let Some(close) = self.close.lock().unwrap_or_else(|e| e.into_inner()).take() {
            close();
        }
    }

    fn note_end(&self, cause: &'static str) {
        let _ = self.diagnostic_end.set(cause);
    }

    fn log_end(&self, cause: &'static str) {
        let kind = if self.target == luna_window::identity::Target::ThisPc { "native-link-ended" } else { "guest-link-ended" };
        crate::diagnostics::record(kind, cause, self.serial);
    }

    fn fail_pending(&self, why: &str) {
        let waiting = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        for (_, tx) in waiting.into_iter().flatten() {
            let _ = tx.send(Err(why.into()));
        }
    }

    /// The connection has ended (`pending` let go): a request on it that
    /// failed may or may not have reached the core.
    fn ended(&self) -> bool {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }
}

/// A core as an update tells it from another (`CoreId`).
fn identity(core: &Welcome) -> CoreId {
    CoreId { pid: core.pid, started: core.started, build: core.build.clone() }
}

/// Writes the frames handed over, in order, until every sender is gone (the
/// connection let go) or a write fails. On a failure the connection is over:
/// it is logged, whoever waits on an answer hears that the core cannot be
/// reached, no request is let in after, and no frame is taken.
fn writer(mut stream: impl Write, frames: std::sync::mpsc::Receiver<Vec<u8>>, conn: std::sync::Weak<Conn>, backlog: &Backlog) {
    for frame in frames {
        let _time = crate::diagnostics::time("link-write", "connection-writer");
        if let Err(e) = stream.write_all(&frame).and_then(|_| stream.flush()) {
            let cause = crate::diagnostics::io_kind(e.kind());
            if let Some(conn) = conn.upgrade() {
                // Readers attribute a closed transport before reporting it.
                if !transport_closed(cause) {
                    crate::log::warn("core", &format!("writing to the core failed: {e}"));
                }
                conn.note_end(cause);
                conn.fail_pending(&format!("the core is not reachable: {e}"));
                conn.close();
            }
            return;
        }
        backlog.release(frame.len() as u64);
    }
}

static CURRENT: Mutex<Option<Arc<Conn>>> = Mutex::new(None);
/// Which connection is the current one: a restart replaces it, and the old
/// one's end must not then read as the new core going down.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(10);
/// A restart under way: one at a time, or two would both say hello to the new
/// core as `ui` and every event would reach the page twice. `connect` lets go
/// of it once the new link is set up.
static RESTARTING: AtomicBool = AtomicBool::new(false);
/// Held while a connection is made the current one or let go: a way back to
/// a core that let the window go (`rejoin`) checks there that no restart has
/// begun since, and a restart's own link waits for it to be done.
static TAKING: Mutex<()> = Mutex::new(());
pub(crate) static ATTACHING: Mutex<()> = Mutex::new(());

thread_local! {
    static REQUESTED_CONNECTION: std::cell::Cell<Option<Option<u64>>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn native_binding() -> luna_window::identity::Binding {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    let conn = current.as_ref().filter(|c| !c.ended());
    luna_window::identity::Binding {
        target: Default::default(),
        generation: 0,
        coordinator: None,
        revision: conn.map(|c| c.serial),
        incarnation: conn.and_then(|c| c.incarnation.clone()),
    }
}

#[cfg(test)]
pub(crate) fn native_connection() -> Option<u64> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|c| c.serial)
}

pub(crate) fn for_native_attachment<T>(connection: Option<Option<u64>>, call: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let old = REQUESTED_CONNECTION.replace(connection);
    let result = call();
    REQUESTED_CONNECTION.set(old);
    result
}

fn check_connection(conn: Option<&Conn>) -> Result<(), String> {
    if REQUESTED_CONNECTION.get().is_none_or(|expected| expected == conn.map(|c| c.serial)) {
        Ok(())
    } else {
        Err("the core attachment changed".into())
    }
}

/// The native UI link alone carries coordinator operations.
pub(crate) fn coordinate(op: crate::environments::coordinator::Operation) -> Result<Value, String> {
    use crate::environments::coordinator::COMMAND;
    let conn = current_by(std::time::Instant::now() + LINK_WAIT)?;
    check_connection(Some(&conn))?;
    if !conn.same_release {
        return Err("Docker environments need this version of the native core. Finish your sessions, quit Luna and reopen it.".into());
    }
    let within = coordinator_reply_timeout(&op);
    let args = serde_json::to_value(op).map_err(|e| e.to_string())?;
    // Cancel names a single-use target reservation. A late reply is
    // forgotten without disconnecting the other users of this link.
    let asked = submit_native(&conn, COMMAND.into(), args)?;
    answer_to(&conn, asked, within)
}

fn coordinator_reply_timeout(op: &crate::environments::coordinator::Operation) -> Option<Duration> {
    use crate::environments::coordinator::Operation;
    match op {
        Operation::Cancel { .. } | Operation::CancelCreate { .. } | Operation::Work | Operation::ReportWork { .. } => {
            Some(Duration::from_secs(2))
        }
        // A status inspection can make several individually bounded Docker
        // calls. A live connection delivers its eventual result.
        _ => None,
    }
}

#[test]
fn status_inspection_waits_for_the_coordinator_result() {
    use crate::environments::coordinator::Operation;
    assert_eq!(coordinator_reply_timeout(&Operation::List { status: true, updates: false, refresh: None, only: None }), None);
    assert_eq!(coordinator_reply_timeout(&Operation::Work), Some(Duration::from_secs(2)));
}

fn same_release(core: &Welcome) -> bool {
    core.fingerprint == env!("LUNA_CORE_FP") && core.version == env!("CARGO_PKG_VERSION")
}

fn link() -> &'static Mutex<LinkState> {
    static L: OnceLock<Mutex<LinkState>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(LinkState { state: "starting", ..Default::default() }))
}

/// The link's new state, numbered after the one before it. Emitted outside
/// the lock, so two set at once can reach the window in either order: the
/// revision says which is the latest.
fn set(mut state: LinkState) -> u64 {
    let revision = {
        let mut link = link().lock().unwrap_or_else(|e| e.into_inner());
        state.revision = link.revision + 1;
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(core) = &state.core {
            *known = Some(Known { core: identity(core), process: crate::procs::started_of(core.pid) });
        }
        state.gone = state.state == "down" && known.as_ref().is_some_and(Known::gone);
        *link = state.clone();
        state.revision
    };
    crate::native::native_state(revision, serde_json::to_value(state).unwrap_or_default());
    revision
}

/// The core this window met last: the one a restart is about, whatever state
/// the link is in by then.
struct Known {
    core: CoreId,
    /// When its process was created (`procs::started_of`); None where that
    /// could not be read.
    process: Option<u64>,
}

/// Set with the link's state, under its lock (`set`).
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

impl Known {
    /// Its process has exited, on the system's word (`procs::gone`). A
    /// `core.json` that is gone proves nothing: a core removes it first.
    fn gone(&self) -> bool {
        self.process.is_some_and(|started| crate::procs::gone(self.core.pid, started))
    }
}

/// Waits a moment for the process of a core whose connection ended to be gone
/// too: the system closes the one shortly before the other is over.
fn see_out() {
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    while !KNOWN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(|k| k.process.is_none() || k.gone())
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// From setup, off the main thread: starting a core takes a moment.
pub fn start() {
    std::thread::spawn(|| connect(None, true));
}

/// A core that did not stop for a restart, and why.
struct Refused {
    core: CoreId,
    why: String,
}

/// Why `core`, met now, did not restart: said once, and of the one that
/// refused alone, as another may have come up since.
fn refused_by(refused: &mut Option<Refused>, core: &Welcome) -> Option<String> {
    refused.take().filter(|r| r.core == identity(core)).map(|r| r.why)
}

/// The link where nothing but an elevated core runs, or none can be started
/// that is not: `why`. With a core to restart the window says that itself, as
/// it does at a mismatch, and `error` is why that core did not.
fn elevated(core: Option<Welcome>, why: String, refused: &mut Option<Refused>) -> LinkState {
    let error = match &core {
        Some(core) => refused_by(refused, core),
        None => Some(why),
    };
    LinkState { state: "elevated", core, error, ..Default::default() }
}

/// `refused`: the core that did not stop for the restart this is part of. Its
/// reason is said with it, whatever state it is met in. `replaces`: see `meet`.
fn connect(mut refused: Option<Refused>, replaces: bool) {
    let attaching = ATTACHING.lock().unwrap_or_else(|e| e.into_inner());
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    set(LinkState { state: "starting", ..Default::default() });
    let attached = attach(replaces);
    // Set up, whichever way it went: a restart may be asked again. What
    // follows holds the connection for the core's whole life.
    RESTARTING.store(false, Ordering::SeqCst);
    drop(attaching);
    match attached {
        Ok(Attached::Ours(stream, core)) => {
            let (mut link, mut rejoined) = (Some((stream, core)), false);
            while let Some((stream, core)) = link.take() {
                let Ok((writer, closer)) = stream.try_clone().and_then(|w| Ok((w, stream.try_clone()?))) else {
                    set(LinkState { state: "down", core: None, error: Some("cannot use the connection".into()), ..Default::default() });
                    return;
                };
                let conn = Conn::on_target(
                    writer,
                    OUT_MAX,
                    Some(identity(&core)),
                    Default::default(),
                    core.incarnation.clone(),
                    same_release(&core),
                );
                *conn.close.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || closer.shutdown()));
                // A restart has taken over from here, or is stopping this core
                // to start the next: no core for this connection to stand for.
                // Looked at under the lock every taking of the line holds, so a
                // way back that took its time cannot land over a restart's.
                // `up` is the link revision of this core's `up`, which its
                // events are stamped with (`status::event::stamp`).
                let up = {
                    let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
                    if GENERATION.load(Ordering::SeqCst) != generation || (rejoined && RESTARTING.load(Ordering::SeqCst)) {
                        return;
                    }
                    if rejoined {
                        // The panes start over, as after any core's start.
                        set(LinkState { state: "starting", ..Default::default() });
                    }
                    let made = make_current(&conn, rejoined);
                    made.then(|| {
                        let error = refused_by(&mut refused, &core);
                        set(LinkState { state: "up", core: Some(core), error, ..Default::default() })
                    })
                };
                let Some(up) = up else {
                    // Another core than the one an install holds: not gone
                    // back to until the install is off, the link `starting`
                    // meanwhile. One handed to the installer holds until Luna
                    // ends.
                    crate::log::warn("core", "another core came up while an update is installed; not taken until the install is off");
                    drop((stream, conn));
                    while HELD.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                        if GENERATION.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    link = rejoin(generation, false);
                    continue;
                };
                let reader = crate::native::native_reader(conn.serial);
                let ended = hold(stream, &conn, up, reader);
                if ended == NativeEnd::Expected {
                    return;
                }
                {
                    let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
                    if GENERATION.load(Ordering::SeqCst) != generation || RESTARTING.load(Ordering::SeqCst) {
                        return;
                    }
                    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
                }
                link = rejoin(generation, ended == NativeEnd::InvalidResponse);
                rejoined = true;
            }
            see_out();
            // Not over a restart that began while the way back was tried.
            let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
            if GENERATION.load(Ordering::SeqCst) == generation && !RESTARTING.load(Ordering::SeqCst) && !window_ending() {
                crate::log::warn("core", "the core went away");
                set(LinkState { state: "down", core: None, error: None, ..Default::default() });
            }
        }
        Ok(Attached::Foreign(core)) => {
            crate::log::warn(
                "core",
                &format!(
                    "the running core is build {} (core {}) with {} session(s); waiting for the user to restart it",
                    core.build, core.fingerprint, core.sessions
                ),
            );
            let error = refused_by(&mut refused, &core);
            set(LinkState { state: "mismatch", core: Some(core), error, ..Default::default() });
        }
        Ok(Attached::Elevated { core, why }) => {
            crate::log::error("core", &why);
            set(elevated(core, why, &mut refused));
        }
        Err(e) => {
            crate::log::warn("core", &format!("no core: {e}"));
            set(LinkState { state: "down", core: None, error: Some(e), ..Default::default() });
        }
    }
}

/// Makes `conn` the connection in use, under the hold's lock (`HELD`), so
/// that none comes between an install's check of the core and its
/// installer's start (`CoreHold::check`). A way back (`rejoined`, `rejoin`)
/// to a core other than the one an install holds is refused: false.
fn make_current(conn: &Arc<Conn>, rejoined: bool) -> bool {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if rejoined && held.as_ref().is_some_and(|core| conn.core.as_ref() != Some(core)) {
        return false;
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(conn));
    true
}

/// A core that let this window go is still there to go back to: it does that
/// to a window that fell behind on the output (coreproc.rs `broadcast`), while
/// its sessions run on. Only to a core of this build that answers; one that is
/// gone stays gone until the user restarts it (CoreBanner), never behind their
/// back. Going back, the window says it is starting, so its panes start over
/// and each reattaches from the scrollback (core.store.ts).
fn rejoin(generation: u64, invalid_response: bool) -> Option<(Stream, Welcome)> {
    let _attaching = ATTACHING.lock().unwrap_or_else(|e| e.into_inner());
    if GENERATION.load(Ordering::Acquire) != generation {
        return None;
    }
    let Found::Current(found) = discover().filter(Found::running)? else { return None };
    match hello(&found, "ui") {
        Ok((stream, core)) if core.fingerprint == env!("LUNA_CORE_FP") => {
            if invalid_response {
                crate::log::info("core", "rejoining the running core after an invalid response");
            } else {
                crate::log::warn("core", "the core let this window go and is still running; going back to it");
            }
            Some((stream, core))
        }
        _ => None,
    }
}

fn window_ending() -> bool {
    crate::native::quitting() || crate::sysmenu::session_ending()
}

fn transport_closed(cause: &str) -> bool {
    matches!(cause, "eof" | "broken-pipe" | "connection-reset" | "connection-aborted")
}

fn expected_link_end(cause: &str, stopping: bool, exiting: bool) -> bool {
    (transport_closed(cause) || cause == "truncated-frame") && (stopping || exiting)
}

#[test]
fn partial_frames_are_expected_only_while_closing_locally() {
    for cause in ["eof", "broken-pipe", "truncated-frame"] {
        assert!(expected_link_end(cause, true, false));
        assert!(expected_link_end(cause, false, true));
        assert!(!expected_link_end(cause, false, false));
    }
    for cause in ["invalid-frame", "timeout"] {
        assert!(!expected_link_end(cause, true, true));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum NativeEnd {
    Expected,
    InvalidResponse,
    Lost,
}

/// Reads the core's frames until its end of the connection closes: the core
/// gone, or one that let this window go (`rejoin`).
///
/// `up` is the link revision of the `up` that began this connection: the
/// power rule's states carry it (`status::event::stamp`), so the window can
/// tell a late state of a core since replaced from the new core's.
fn hold(mut stream: impl Read, conn: &Conn, up: u64, reader: Option<(luna_window::Mailbox, luna_window::identity::Binding)>) -> NativeEnd {
    let cause = loop {
        let (kind, payload) = match ipc::read_next_frame(&mut stream) {
            Ok(Some(frame)) => frame,
            Ok(None) => break conn.diagnostic_end.get().copied().unwrap_or("eof"),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break "truncated-frame",
            Err(error) => break crate::diagnostics::io_kind(error.kind()),
        };
        match kind {
            ipc::EVENT => {
                let Some(reader) = &reader else { continue };
                if let Ok(mut ev) = serde_json::from_slice::<Event>(&payload) {
                    luna_window::status::event::stamp(&ev.event, &mut ev.payload, up);
                    if !crate::native::native_event(reader, up, &ev.event, ev.payload, payload.len()) {
                        conn.close();
                        break "window-inbox-ended";
                    }
                }
            }
            ipc::RES => {
                let Ok(res) = serde_json::from_slice::<Res>(&payload) else {
                    // There is no trustworthy request ID in a malformed
                    // response. Close the link and release all its callers.
                    crate::log::warn("core", "invalid response from the core; closing the connection");
                    conn.fail_pending("the core sent an invalid response");
                    conn.close();
                    break "invalid-response";
                };
                let mut pending = conn.pending.lock().unwrap_or_else(|e| e.into_inner());
                let waiting = pending.as_mut().and_then(|p| p.remove(&conn.key(res.id)));
                drop(pending);
                if let Some(tx) = waiting {
                    let _ = tx.send(match res.err {
                        Some(err) => Err(err),
                        None => Ok(res.ok.unwrap_or(Value::Null)),
                    });
                }
            }
            _ => {}
        }
    };
    if let Some((inbox, origin)) = reader {
        inbox.retire(&origin);
    }
    // Whoever is still waiting hears it now rather than never.
    let waiting = conn.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
    for (_, tx) in waiting.into_iter().flatten() {
        let _ = tx.send(Err("the core stopped".into()));
    }
    // Windows can close the core's pipe before delivering WM_ENDSESSION
    // to the window. Wait on this link thread, after releasing its callers.
    #[cfg(windows)]
    if expected_link_end(cause, true, false) && !conn.stopping.load(Ordering::Acquire) && !window_ending() {
        std::thread::sleep(Duration::from_millis(250));
    }
    if expected_link_end(cause, conn.stopping.load(Ordering::Acquire), window_ending()) {
        NativeEnd::Expected
    } else if cause == "invalid-response" {
        NativeEnd::InvalidResponse
    } else {
        conn.log_end(cause);
        NativeEnd::Lost
    }
}

#[test]
fn malformed_native_response_releases_all_pending_callers() {
    let conn = Conn::over(io::sink(), None);
    let (a, first) = channel();
    let (b, second) = channel();
    conn.pending.lock().unwrap().as_mut().unwrap().extend([(conn.key(1), a), (conn.key(2), b)]);
    let frame = [1, 0, 0, 0, ipc::RES, b'{'];
    assert_eq!(hold(frame.as_slice(), &conn, 0, None), NativeEnd::InvalidResponse);
    for call in [first, second] {
        assert_eq!(call.try_recv().unwrap().unwrap_err(), "the core sent an invalid response");
    }
    assert!(conn.ended());
}

#[cfg(luna_test)]
pub(crate) fn drop_test_link() {
    if let Some(conn) = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        conn.note_end("test-link-killed");
        conn.close();
    }
}

enum Attached {
    Ours(Stream, Welcome),
    /// Another build's, with sessions in it.
    Foreign(Welcome),
    /// No core to work with that is not run as administrator (elevation.rs):
    /// this window cannot start one, or the one running is elevated. `core`
    /// is that one when a restart would replace it: it has sessions.
    Elevated {
        core: Option<Welcome>,
        why: String,
    },
}

/// What a window does with the core it finds running.
#[derive(Debug, PartialEq)]
enum Verdict {
    Attach,
    /// Another build's with sessions: left until the person says to restart it.
    Foreign,
    /// Stopped and replaced at once: another build's with no session, or an
    /// elevated one with none.
    Replace,
    /// An older version's, its sessions stopped for an update
    /// (`Welcome::stopped_for_update`), whose sessions are all what idle
    /// helpers' turns left (`Welcome::left_only`), as that stop leaves it: replaced at
    /// once if it says so still as it is asked to stop (`stop_if_left_only`),
    /// else left as `Foreign`.
    ReplaceLeftOnly,
    /// Run as administrator, with sessions: left until the person says to
    /// restart it, never worked with. Their CLIs run elevated.
    Elevated,
}

/// What this window read of the core's token, fail closed: only a token read
/// as ordinary is one. One that could not be read at all is not worked with.
fn counts_as_elevated(read: Option<bool>) -> bool {
    read != Some(false)
}

/// `elevated`: what the core's token says, read by this window
/// (`counts_as_elevated`); a core older than the check does not say so itself.
/// `v1`: a core of protocol 1, another build's whatever it says.
fn verdict(core: &Welcome, elevated: bool, v1: bool) -> Verdict {
    if elevated || core.refused.is_some() {
        return if core.sessions > 0 { Verdict::Elevated } else { Verdict::Replace };
    }
    if !v1 && core.fingerprint == env!("LUNA_CORE_FP") {
        return Verdict::Attach;
    }
    if core.environment_work {
        return Verdict::Foreign;
    }
    if core.sessions == 0 {
        return Verdict::Replace;
    }
    // What idle helpers' turns left is no work of the person's to ask about
    // when this window is the update of that core: one of an older version
    // whose sessions were stopped for an update, a stop the person agreed to,
    // which ended what it could; the core's going ends the rest. Not a core
    // left by an install by hand beside it, nor a newer version's, nor the same
    // version's built otherwise (a dev build). A pane or a turn is work.
    let older = crate::cli::version_cmp(&core.version, env!("CARGO_PKG_VERSION")).is_lt();
    if !v1 && older && core.stopped_for_update && core.sessions == core.left_only {
        return Verdict::ReplaceLeftOnly;
    }
    Verdict::Foreign
}

/// An elevated core that this window can neither talk to nor stop: only one
/// of its own rights can, or time. A core of this build or later lets an
/// ordinary window in to stop it (peer.rs `StopOnly`), so this is another's:
/// with no session, it leaves ten minutes after its last window went
/// (coreproc.rs `leave_when_alone`).
const ELEVATED_STUCK: &str = "A Luna core started as administrator is running, and Luna cannot stop it without \
    administrator rights. With no session in it, it leaves by itself ten minutes after its last window closed: start Luna \
    again then. Or sign out of Windows, or run `luna --stop-core` as administrator.";

/// The running core of this build, started if need be. `replaces`: see `meet`.
fn attach(replaces: bool) -> Result<Attached, String> {
    // An elevated core that would not answer: if no new core can start beside
    // it, that one is why. Its pid alone proves nothing: after a reboot it may
    // be some process of SYSTEM's that this window cannot open either.
    let mut silent_elevated = None;
    // A core.json whose core is gone — the PC went down under it, and its
    // pid may be another program's by now — is not tried: a connect to its
    // endpoint would only fail, or reach whatever took its name.
    if let Some(found) = discover().filter(Found::running) {
        let elevated = counts_as_elevated(crate::elevation::process_elevated(found.pid()));
        match meet(&found, elevated, replaces) {
            Met::Ours(stream, core) => return Ok(Attached::Ours(stream, core)),
            Met::Done(attached) => return Ok(attached),
            Met::Replaced => {}
            // An elevated core may refuse a window that is not (a check of the
            // caller's integrity), and its lock keeps any other from starting.
            Met::Silent if elevated => silent_elevated = Some(found),
            // A core that does not answer; a new one overwrites its core.json.
            Met::Silent => {}
        }
    }
    let how = match crate::elevation::plan(&crate::elevation::System) {
        crate::elevation::Launch::Refused(r) => return Ok(Attached::Elevated { core: None, why: r.message() }),
        how => how,
    };
    let mut before = discover().map(|d| d.pid());
    let deadline = std::time::Instant::now() + START_WAIT;
    let mut launch_needed = true;
    while std::time::Instant::now() < deadline {
        if launch_needed {
            match launch(&how) {
                Err(e) if how != crate::elevation::Launch::Directly => {
                    let why = format!("{} Starting its core with this desktop's ordinary rights failed: {e}", crate::elevation::ADMIN);
                    return Ok(Attached::Elevated { core: None, why });
                }
                started => started?,
            }
            launch_needed = false;
        }
        std::thread::sleep(Duration::from_millis(100));
        // Another window may have won the singleton race with a different
        // build. Discovery changing does not prove which process started.
        let Some(found @ Found::Current(_)) = discover().filter(|d| Some(d.pid()) != before) else { continue };
        let elevated = counts_as_elevated(crate::elevation::process_elevated(found.pid()));
        if let Some(attached) = after_launch(&found, elevated, replaces)? {
            return Ok(attached);
        }
        before = Some(found.pid());
        launch_needed = true;
    }
    if silent_elevated.is_some_and(|d| d.running()) {
        return Ok(Attached::Elevated { core: None, why: ELEVATED_STUCK.into() });
    }
    Err(format!("no core came up within {}s", START_WAIT.as_secs()))
}

/// Only an idle, incompatible core that was actually stopped needs
/// another launch. Keep the original deadline across competing starts.
fn after_launch(found: &Found, elevated: bool, replaces: bool) -> Result<Option<Attached>, String> {
    match meet(found, elevated, replaces) {
        Met::Ours(stream, core) => Ok(Some(Attached::Ours(stream, core))),
        Met::Done(attached) => Ok(Some(attached)),
        Met::Replaced if elevated => Ok(Some(Attached::Elevated { core: None, why: crate::elevation::ADMIN.into() })),
        Met::Replaced => Ok(None),
        Met::Silent => Err("the new core does not answer or failed its identity check".into()),
    }
}

/// What came of meeting the core a `core.json` names.
enum Met {
    /// Of this build: the line to keep.
    Ours(Stream, Welcome),
    /// Left as it is, for the person to decide on, or one that cannot be
    /// replaced from here.
    Done(Attached),
    /// Stopped: a new one is to be started.
    Replaced,
    /// It did not answer.
    Silent,
}

/// The line to a core met, by the protocol it speaks.
enum Line {
    Current(Stream),
    V1(v1::Link),
}

impl Line {
    /// Says whether it went (`stop_as`).
    fn stop(self, pid: u32) -> bool {
        match self {
            Line::Current(stream) => stop(stream, pid),
            Line::V1(link) => link.stop(pid),
        }
    }
}

/// Says hello to the core `found` names, as `role`, in its protocol.
fn greet(found: &Found, role: &str) -> io::Result<(Line, Welcome)> {
    match found {
        Found::Current(d) => hello(d, role).map(|(s, core)| (Line::Current(s), core)),
        Found::V1(d) => v1::hello(d, role).map(|(link, core)| (Line::V1(link), core)),
    }
}

/// Says hello to the running core `found` names and decides on it
/// (`verdict`): kept, left alone, or stopped to be replaced. A protocol-1 core
/// is never kept: it hears a hello, and a shutdown when it has no session, and
/// nothing else.
///
/// Without `replaces` it stops none: a restart the person asked for stops the
/// core they were asked about (`stop_found`), and one met after that is another,
/// or refused. It is shown as it is, for them to decide on.
fn meet(found: &Found, elevated: bool, replaces: bool) -> Met {
    let Ok((line, core)) = greet(found, "ui") else { return Met::Silent };
    let verdict = match verdict(&core, elevated, matches!(line, Line::V1(_))) {
        Verdict::Replace if !replaces && (elevated || core.refused.is_some()) => Verdict::Elevated,
        Verdict::Replace | Verdict::ReplaceLeftOnly if !replaces => Verdict::Foreign,
        verdict => verdict,
    };
    match verdict {
        Verdict::Attach => match line {
            Line::Current(stream) => Met::Ours(stream, core),
            // Never so (`verdict`); were it, another build's all the same.
            Line::V1(_) => Met::Done(Attached::Foreign(core)),
        },
        Verdict::Foreign => Met::Done(Attached::Foreign(core)),
        Verdict::Elevated => {
            let why = format!(
                "The sessions are running in a Luna core started as administrator ({} running). Restart it to run them \
                 normally: they quit and resume in the new one.",
                core.sessions
            );
            Met::Done(Attached::Elevated { core: Some(core), why })
        }
        Verdict::Replace => {
            let administrator = elevated || core.refused.is_some();
            let how = if administrator { "run as administrator" } else { "of another build" };
            let message = format!("the running core is {how} (build {}, core {}); replacing it", core.build, core.fingerprint);
            if administrator {
                crate::log::warn("core", &message);
            } else {
                crate::log::info("core", &message);
            }
            // Refused, it is held for an update this window is not
            // (coreproc.rs `requests`): left alone, as another build's with
            // sessions is, rather than a second core started beside it.
            if !line.stop(found.pid()) {
                return Met::Done(Attached::Foreign(core));
            }
            if elevated && found.running() {
                return Met::Done(Attached::Elevated { core: None, why: ELEVATED_STUCK.into() });
            }
            Met::Replaced
        }
        Verdict::ReplaceLeftOnly => {
            let Line::Current(stream) = line else { return Met::Done(Attached::Foreign(core)) };
            crate::log::warn(
                "core",
                &format!(
                    "the running core is an older version's (build {}, core {}) with only what helpers' turns left running; replacing it",
                    core.build, core.fingerprint
                ),
            );
            if stop_if_left_only(stream, found.pid()) {
                Met::Replaced
            } else {
                Met::Done(Attached::Foreign(core))
            }
        }
    }
}

fn discover() -> Option<Found> {
    Found::parse(&std::fs::read(ipc::discovery_file()).ok()?)
}

/// Connects to the core `found` names without saying hello. The endpoint's server
/// must be the process the file names, or nothing is said: a name served by
/// anyone else (one who took it while it was free) learns nothing, and the
/// window opens it for identification only, so it can act as nobody.
pub(crate) fn connect_verified(found: &Discovery, within: Duration) -> io::Result<Stream> {
    let stream = Stream::connect(&found.endpoint, within)?;
    let server = stream.server_pid()?;
    if server != found.pid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the core's endpoint is served by pid {server}, not by the core's pid {}", found.pid),
        ));
    }
    Ok(stream)
}

pub(crate) fn hello(found: &Discovery, role: &str) -> io::Result<(Stream, Welcome)> {
    let mut stream = connect_verified(found, CONNECT_WAIT)?;
    stream.set_read_timeout(Some(HELLO_WAIT))?;
    let args = serde_json::to_value(Hello {
        proto: ipc::PROTO,
        role: role.into(),
        fingerprint: Some(env!("LUNA_CORE_FP").into()),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        guest: None,
    })?;
    ipc::send(&mut stream, ipc::REQ, &Req { id: 1, cmd: "hello".into(), args })?;
    let res: Res = ipc::recv(&mut stream, ipc::RES)?;
    let core: Welcome = match (res.ok, res.err) {
        (Some(ok), None) => serde_json::from_value(ok)?,
        (_, err) => return Err(io::Error::other(err.unwrap_or_else(|| "refused".into()))),
    };
    // Older builds can still be counted and stopped before replacement.
    if found.incarnation != core.incarnation || (core.fingerprint == env!("LUNA_CORE_FP") && !core.has_incarnation()) {
        return Err(io::Error::other("the core incarnation did not match discovery"));
    }
    stream.set_read_timeout(None)?;
    Ok((stream, core))
}

/// Asks a core to stop and waits for it to be gone, which its end of the
/// connection closing says: the process exiting is what closes it. It asks
/// its sessions to quit first, so this can take some seconds. One still
/// there well past their grace is killed with everything it started, the
/// sessions' CLIs among them: stopping must leave nothing of Luna running.
/// The core's endpoint, or a protocol-1 core's socket (v1.rs). Says whether
/// it went: one held for an update refuses (coreproc.rs `requests`).
fn stop<S: Read + Write + crate::endpoint::Timeouts>(stream: S, pid: u32) -> bool {
    stop_as(stream, pid, Value::Null).is_ok()
}

/// Only an explicit user stop may proceed without guest observations.
/// Automatic replacement, including an older window's plain stop,
/// must still ask the native core to confirm its guests are idle.
fn quit<S: Read + Write + crate::endpoint::Timeouts>(stream: S, pid: u32) -> Result<(), String> {
    stop_as(stream, pid, serde_json::json!({"quit":true}))
}

/// `stop`, but only if the core still holds nothing but what helpers' turns
/// left (`Verdict::ReplaceLeftOnly`): it looks again as it is asked, and
/// refuses with a pane or a helper's turn in it (coreproc.rs `left_only_now`).
/// Says whether it went; one that refused is left running, untouched.
fn stop_if_left_only<S: Read + Write + crate::endpoint::Timeouts>(stream: S, pid: u32) -> bool {
    stop_as(stream, pid, serde_json::json!({ "ifLeftOnly": true })).is_ok()
}

/// Asks the core to stop with `args` and, unless it refuses, waits for it to
/// be gone, as `stop` does. An error is why it did not go.
///
/// A core whose answer says Claude Code is removing a worktree in it
/// (`removing`, coreproc.rs `requests`) waits for that before it leaves, up
/// to `pty::REMOVAL_WAIT` (coreproc.rs `see_removals_out`), and is waited
/// for as long: killed at `STOP_WAIT`, it would take the removal with it, half
/// done. It says so as it answers, and again as it begins to wait.
fn stop_as<S: Read + Write + crate::endpoint::Timeouts>(stream: S, pid: u32, args: Value) -> Result<(), String> {
    let mut stream = stream;
    ipc::send(&mut stream, ipc::REQ, &Req { id: 2, cmd: "shutdown".into(), args }).map_err(|_| UNANSWERED)?;
    wait_for_stop(stream, pid, STOP_WAIT)
}

fn quit_notice(body: String) {
    crate::log::warn("quit", &body);
    let _ = crate::desktop::notify::show(crate::desktop::notify::Notice {
        title: "Luna could not confirm Quit".into(),
        body,
        ..Default::default()
    });
}

fn unconfirmed(names: &[String], local: bool, why: &str) -> String {
    let pc = if local { "This PC stopped." } else { "This PC sessions may still be running." };
    let guests =
        if names.is_empty() { "Guest stops unconfirmed.".into() } else { format!("Guest stops unconfirmed for {}.", names.join(", ")) };
    format!("{pc} {guests} {why}")
}

// A flush request, and only that request, means this core accepted Quit.
// Retry the pre-admission refusal without consuming the shutdown grace.
fn request_quit<S: Read + Write + crate::endpoint::Timeouts>(
    stream: &mut S,
    args: Value,
    within: Duration,
) -> io::Result<Result<(), String>> {
    let req = Req { id: 2, cmd: "quit_all".into(), args };
    let until = std::time::Instant::now() + within;
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(left))?;
        ipc::send(stream, ipc::REQ, &req)?;
        stream.set_read_timeout(Some(until.saturating_duration_since(std::time::Instant::now())))?;
        let res: Res = ipc::recv(stream, ipc::RES)?;
        if res.id != req.id {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Some(why) = res.err {
            let pause = Duration::from_millis(100);
            if why == ipc::LOCAL_QUIT_ONLY || until.saturating_duration_since(std::time::Instant::now()) <= pause {
                return Ok(Err(why));
            }
            std::thread::sleep(pause);
        } else if res.ok.is_some_and(|v| v["flush"] == true) {
            return Ok(Ok(()));
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
}

fn quit_with_guests<S: Read + Write + crate::endpoint::Timeouts>(
    mut stream: S,
    pid: u32,
    args: Value,
    within: Duration,
    reconnect: impl FnOnce() -> bool,
) -> Result<bool, (bool, String)> {
    match request_quit(&mut stream, args, within) {
        Ok(Ok(())) => {
            let written = crate::native::flush_for_quit();
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let _ = ipc::send(&mut stream, ipc::QUIT_FLUSHED, &written);
            Ok(wait_for_stop(stream, pid, STOP_WAIT + Duration::from_secs(24)).is_ok())
        }
        Ok(Err(why)) => Err((quit(stream, pid).is_ok(), why)),
        Err(e) => {
            // A timed-out read can have consumed part of a frame, or
            // the next answer could be the late flush. Use a fresh ctl.
            drop(stream);
            Err((reconnect(), format!("No all-target acknowledgment. {e}")))
        }
    }
}

const UNANSWERED: &str = "It did not answer.";

fn wait_for_stop<S: Read + Write + crate::endpoint::Timeouts>(mut stream: S, pid: u32, within: Duration) -> Result<(), String> {
    let mut deadline = std::time::Instant::now() + within;
    let gone = loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break false;
        }
        match ipc::read_frame(&mut stream) {
            Ok((ipc::RES, payload)) => {
                let Some(res) = serde_json::from_slice::<Res>(&payload).ok().filter(|res| res.id == 2) else { continue };
                if let Some(why) = res.err {
                    crate::log::info("core", &format!("the core (pid {pid}) would not stop: {why}"));
                    return Err(why);
                }
                if let Some(lines) = res.ok.as_ref().and_then(|v| v.get("targets")).and_then(Value::as_array) {
                    let mut missing = Vec::new();
                    for line in lines.iter().filter_map(Value::as_str) {
                        crate::log::info("quit", line);
                        if line.ends_with("not confirmed") {
                            missing.push(line);
                        }
                    }
                    if !missing.is_empty() {
                        quit_notice(missing.join("\n"));
                    }
                }
                let removing = res.ok.as_ref().and_then(|ok| ok.get("removing")).and_then(Value::as_u64).unwrap_or(0);
                if removing > 0 {
                    crate::log::info(
                        "core",
                        &format!("the core (pid {pid}) waits for {removing} worktree removal(s) before it stops; waiting with it"),
                    );
                    deadline = std::time::Instant::now() + crate::pty::REMOVAL_WAIT + STOP_WAIT;
                }
            }
            Ok(_) => {}
            Err(e) => break !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut),
        }
    };
    if !gone {
        crate::log::warn("core", &format!("the core (pid {pid}) did not stop in time; killing it"));
        crate::pty::kill_tree(Some(pid));
    }
    Ok(())
}

/// Asks the core a command and waits for the answer.
pub(crate) fn request(cmd: String, args: Value) -> Result<Value, String> {
    request_within(cmd, args, None, None)
}

/// `request`, waiting `within` at most where given, a core still starting
/// included: past it the request is given up, its entry gone from the
/// connection's pending ones, so a caller that stopped waiting (the native
/// window's look at the sessions, every few seconds) leaves no thread
/// blocked behind it on a connection that has stopped answering.
pub(crate) fn request_within(
    cmd: String,
    args: Value,
    within: Option<Duration>,
    selected: Option<&mut luna_window::identity::Binding>,
) -> Result<Value, String> {
    let started = std::time::Instant::now();
    let conn = current_by(started + within.map_or(LINK_WAIT, |w| w.min(LINK_WAIT)))?;
    // A reply may wait on the UI thread across a reconnect. Record the
    // connection that receives the request before waiting for its answer.
    if let Some(binding) = selected {
        binding.revision = Some(conn.serial);
        binding.incarnation.clone_from(&conn.incarnation);
    }
    let asked = submit_native(&conn, cmd, args)?;
    answer_to(&conn, asked, within.map(|w| w.saturating_sub(started.elapsed())))
}

/// The connection in use. The panes ask for their sessions as soon as the
/// page is up, which can be before the core is: while it is being found,
/// started or replaced, they wait rather than fail, until `deadline`.
fn current_by(deadline: std::time::Instant) -> Result<Arc<Conn>, String> {
    loop {
        let taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
        let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
        check_connection(current.as_deref())?;
        if let Some(conn) = current {
            return Ok(conn);
        }
        if REQUESTED_CONNECTION.get().is_some() {
            return Err("the core is not running".into());
        }
        drop(taking);
        let starting = link().lock().unwrap_or_else(|e| e.into_inner()).state == "starting";
        if !starting || std::time::Instant::now() >= deadline {
            return Err("the core is not running".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Calls off of an update the window told the core of (`update_called_off`),
/// counted: a stop is asked, the first time or again, only where none came
/// since it began (`stop_all_sessions`), decided and queued under this lock,
/// so a stop either goes out before a call off or not at all.
static STOPS_CALLED_OFF: Mutex<u64> = Mutex::new(0);

/// The native window calls an update off (`update_called_off`, passed on to
/// the core as it is, after this): a stop still trying (`stop_all_sessions`)
/// asks no more.
pub(crate) fn update_called_off() {
    *STOPS_CALLED_OFF.lock().unwrap_or_else(|e| e.into_inner()) += 1;
}

/// Cancel the host's pending stop, and release only the core named by it.
/// A new connection can serve the call only if it leads to that same core.
pub(crate) fn call_off_update(cmd: String, args: Value) -> Result<Value, String> {
    #[derive(serde::Deserialize)]
    struct CallOff {
        core: Option<CoreId>,
    }
    let CallOff { core } = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    update_called_off();
    let Some(core) = core else { return Ok(Value::Null) };
    let conn = current_by(std::time::Instant::now() + LINK_WAIT)?;
    if conn.core.as_ref() != Some(&core) {
        return Err(CORE_CHANGED.to_owned());
    }
    let asked = submit_native(&conn, cmd, json!({}))?;
    answer_to(&conn, asked, None)
}

/// The native window's stop of the sessions before an update
/// (`stop_all_sessions`), `{ core, confirmed }`: the core the update's panel
/// was drawn for (`CoreId`) and the sessions the person agreed to stop there,
/// by id. Answered `{ stopped, core }`: how many the core stopped and which
/// core that was, the one the install is then held to. The request goes to
/// the core named alone: the window's view of the link lags, and a core
/// that took over meanwhile has sessions nobody was asked about, so a
/// connection to any other, found at once or once a core still starting is
/// up, has the stop refused with `CORE_CHANGED` before anything is asked.
/// The core is handed `confirmed` and refuses a stop that would end a
/// session not among them (pty `stop_all_sessions`). A connection that ends
/// before the answer leaves unknown whether its core stopped them; where
/// this window gets back to the same core (`rejoin`) within the window's own
/// wait (`STOP_LIMIT`), the stop is asked again there, where what is stopped
/// already stops nothing. Neither the first ask nor another goes out once
/// the update was called off since the stop began (`STOPS_CALLED_OFF`).
pub(crate) fn stop_all_sessions(cmd: String, args: Value) -> Result<Value, String> {
    let called_off = *STOPS_CALLED_OFF.lock().unwrap_or_else(|e| e.into_inner());
    stop_since(cmd, args, called_off)
}

/// What the window's stop asks (`stop_all_sessions`).
#[derive(serde::Deserialize)]
struct StopAsk {
    core: Option<CoreId>,
    confirmed: Vec<String>,
}

/// The core a stop is for, and what the core is asked: the sessions
/// confirmed, and nothing else of the window's. A stop that names no core
/// was confirmed for none, and goes nowhere.
fn stop_for(args: Value) -> Result<(CoreId, Value), String> {
    let ask: StopAsk = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    let core = ask.core.ok_or_else(|| CORE_CHANGED.to_owned())?;
    Ok((core, json!({ "confirmed": ask.confirmed })))
}

/// `stop_all_sessions`, begun when `called_off` calls off had come.
fn stop_since(cmd: String, args: Value, called_off: u64) -> Result<Value, String> {
    let (confirmed, args) = stop_for(args)?;
    let deadline = std::time::Instant::now() + luna_window::status::STOP_LIMIT;
    let mut conn = current_by(deadline)?;
    let mut lost = None;
    loop {
        // The way back below is to the same core alone; the first
        // connection may be to any.
        if conn.core.as_ref() != Some(&confirmed) {
            return Err(CORE_CHANGED.to_owned());
        }
        // Queued under the call offs' lock: one that comes after this is
        // sent after the stop, on the same connection.
        let asked = {
            let now = STOPS_CALLED_OFF.lock().unwrap_or_else(|e| e.into_inner());
            if *now != called_off {
                return Err(lost.unwrap_or_else(|| "the update was called off".to_owned()));
            }
            submit_native(&conn, cmd.clone(), args.clone())?
        };
        if let Some(why) = &lost {
            crate::log::warn("core", &format!("the sessions' stop lost its connection ({why}); asked the same core again"));
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let why = match answer_to(&conn, asked, Some(left)) {
            Ok(stopped) => return Ok(json!({ "stopped": stopped, "core": conn.core })),
            Err(why) => why,
        };
        if !conn.ended() {
            return Err(why);
        }
        match back_to(&conn, deadline) {
            Some(again) => (conn, lost) = (again, Some(why)),
            None => return Err(why),
        }
    }
}

/// The connection that took over from `old`, which has ended, where it is to
/// the same core (`rejoin`), by `deadline`; None for another core's, or once
/// there is none to wait for.
fn back_to(old: &Arc<Conn>, deadline: std::time::Instant) -> Option<Arc<Conn>> {
    while std::time::Instant::now() < deadline {
        let taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
        let now = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|c| !Arc::ptr_eq(c, old));
        drop(taking);
        if let Some(conn) = now {
            return (conn.core.is_some() && conn.core == old.core).then_some(conn);
        }
        // Still `up` while the way back is tried, `starting` once it is found.
        let state = link().lock().unwrap_or_else(|e| e.into_inner()).state;
        if !matches!(state, "up" | "starting") {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Validate and queue under the same lock as rejoin. Wait outside it.
fn submit_native(conn: &Arc<Conn>, cmd: String, args: Value) -> Result<Asked, String> {
    let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
    if !CURRENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|c| Arc::ptr_eq(c, conn)) {
        return Err("the core attachment changed".into());
    }
    check_connection(Some(conn))?;
    submit(conn, cmd, args)
}

/// One request on `conn`, its answer waited for `within` at most where
/// given: past it, its pending entry goes.
#[cfg(test)]
fn ask(conn: &Conn, cmd: String, args: Value, within: Option<Duration>) -> Result<Value, String> {
    let asked = submit(conn, cmd, args)?;
    answer_to(conn, asked, within)
}

/// A request handed to `conn`'s writer, not waited on: its number and where
/// its answer comes (`answer_to`).
type Asked = (u64, &'static str, std::sync::mpsc::Receiver<Result<Value, String>>);

/// One request queued on `conn` (`ask`'s first half): waits on nothing.
fn submit(conn: &Conn, cmd: String, args: Value) -> Result<Asked, String> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let name = corecmd::diagnostic_name(&cmd);
    let frame = ipc::encode(ipc::REQ, &Req { id, cmd, args }).map_err(|e| e.to_string())?;
    let (tx, rx) = channel();
    match conn.pending.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        Some(pending) if pending.len() < 128 => pending.insert(conn.key(id), tx),
        Some(_) => return Err("too many requests waiting for the core".into()),
        None => return Err("the core stopped".into()),
    };
    if let Err(e) = conn.send(frame) {
        forget(conn, id);
        return Err(e);
    }
    Ok((id, name, rx))
}

/// The request `id` on `conn` waited for no more.
fn forget(conn: &Conn, id: u64) {
    if let Some(pending) = conn.pending.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        pending.remove(&conn.key(id));
    }
}

/// What a request given up on says, before for how long it waited.
pub(crate) const NO_ANSWER: &str = "no answer from the core within";

/// The answer to a request `submit` queued on `conn` (`ask`'s second half).
fn answer_to(conn: &Conn, (id, name, rx): Asked, within: Option<Duration>) -> Result<Value, String> {
    let Some(within) = within else { return rx.recv().unwrap_or_else(|_| Err("the core stopped".into())) };
    match rx.recv_timeout(within) {
        Ok(answer) => answer,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            forget(conn, id);
            // An answer that came as the entry went is still the answer.
            rx.try_recv().unwrap_or_else(|_| {
                crate::diagnostics::record("command-timeout", name, within.as_millis() as u64);
                Err(format!("{NO_ANSWER} {} ms", within.as_millis()))
            })
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err("the core stopped".into()),
    }
}

/// Starts a core of this build, detached: it is meant to outlive the window.
/// `how` is never a refusal: `attach` has stopped at one.
fn launch(how: &crate::elevation::Launch) -> Result<(), String> {
    let exe = core_exe()?;
    let cmd = core_command(&exe);
    let started = match how {
        // The Secondary Logon service creates it, not this window: it
        // inherits none of the window's handles, and no console.
        crate::elevation::Launch::AsShell(shell) => {
            crate::log::info("core", "this window runs as administrator; starting the core with the desktop shell's token");
            crate::elevation::spawn_as_shell(*shell, &cmd)
        }
        _ => spawn_detached(cmd),
    };
    started.map_err(|e| format!("cannot start {}: {e}", exe.display()))
}

/// Exercise the real native launcher from a test process without a window.
#[cfg(all(luna_test, target_os = "linux"))]
pub(crate) fn test_start_from_args() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--test-start-native-core")) {
        return false;
    }
    if let Err(e) = launch(&crate::elevation::Launch::Directly) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    true
}

/// The core's command line: where its data and log are, and the window's exe.
/// Nothing that lets anyone in, as there is nothing of the kind to pass.
fn core_command(exe: &std::path::Path) -> std::process::Command {
    let data = crate::paths::data_dir();
    let mut cmd = std::process::Command::new(exe);
    cmd.env_remove(crate::environments::GUEST_ENV)
        .env_remove(crate::environments::GUEST_VOLUME)
        .arg(crate::coreproc::FLAG)
        .arg("--data-dir")
        .arg(&data)
        .arg("--log")
        .arg(crate::log::path())
        // Its own exe is a copy, and a restart of the PC starts this one again.
        .args(std::env::current_exe().ok().map(|exe| [std::ffi::OsString::from("--window-exe"), exe.into()]).into_iter().flatten())
        // Not in any project folder, so it never holds one open.
        .current_dir(&data)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    cmd
}

/// Out of any job the window was started in, so closing that job does not
/// take the core. A job that forbids breaking away refuses the first try.
#[cfg(windows)]
fn spawn_detached(mut cmd: std::process::Command) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
    let flags = DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0;
    cmd.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB.0);
    cmd.spawn().or_else(|_| cmd.creation_flags(flags).spawn()).map(drop)
}

/// A process group of its own, so a signal to the window's group (a terminal
/// closing) does not reach it.
#[cfg(unix)]
fn spawn_detached(cmd: std::process::Command) -> io::Result<()> {
    spawn_reaped(cmd).map(drop)
}

/// The window stays the parent of what it starts: a core that ends while the
/// window is open is a zombie until somebody waits for it. A thread does, for
/// as long as that core runs. Its pid.
#[cfg(unix)]
fn spawn_reaped(mut cmd: std::process::Command) -> io::Result<u32> {
    use std::os::unix::process::CommandExt;
    let mut child = cmd.process_group(0).spawn()?;
    let pid = child.id();
    let waiting = std::thread::Builder::new().name("core-reaper".into()).spawn(move || child.wait());
    if let Err(e) = waiting {
        crate::log::warn("core", &format!("nothing waits for the core started as pid {pid}: {e}"));
    }
    Ok(pid)
}

/// The exe the core runs from. On Windows a copy per build under
/// `<data>/core/<copy key>/`: the installer replaces `luna.exe` while a
/// core keeps running, which it could not do to a file in use. Elsewhere the
/// running file can be replaced under a process, and the exe itself serves.
fn core_exe() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !cfg!(windows) {
        return Ok(exe);
    }
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "luna".into());
    let dir = ipc::core_dir().join(ipc::copy_key());
    let copy = dir.join(format!("{stem}-core.exe"));
    if !copy.exists() {
        ipc::prepare_core_dir().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = copy.with_extension("exe.tmp");
        std::fs::copy(&exe, &tmp).map_err(|e| format!("copy to {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &copy).map_err(|e| e.to_string())?;
    }
    Ok(copy)
}

/// Has the core stop: its sessions are asked to quit first, then it leaves.
/// Returns once it is gone, or once it has refused (one held for an update,
/// coreproc.rs `requests`), with its reason: `--stop-core` says so in its exit
/// code.
pub fn shut_down() -> Result<(), String> {
    stop_native(None)
}

/// Only the window's explicit Quit ends guest work. A core restart,
/// automatic replacement and --stop-core retain the local stop protocol.
pub(crate) fn quit_all(guests: Vec<crate::environments::EnvironmentId>) -> bool {
    stop_native(Some(guests)).is_ok()
}

/// The connection in use is about to end on purpose: not news for the log
/// or the page, and not one for a way back (`rejoin`) to make current again.
fn let_go() {
    let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(conn) = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        conn.stopping.store(true, Ordering::Release);
    }
}

/// Has the core `found` names stop, and says why it did not. `only`: the one
/// core that may be stopped, by what it says of itself on the connection the
/// stop goes down. Another is left as it is, which is no refusal.
fn stop_found(found: &Found, only: Option<&CoreId>) -> Result<(), String> {
    let (line, core) = match greet(found, "ctl") {
        Ok(met) => met,
        Err(_) if !found.running() || only.is_some_and(|only| only.pid != found.pid()) => return Ok(()),
        Err(_) => return Err(UNANSWERED.into()),
    };
    if only.is_some_and(|only| *only != identity(&core)) {
        crate::log::info("core", &format!("core pid {} is not the one a restart was asked for; not stopped", core.pid));
        return Ok(());
    }
    match line {
        Line::Current(stream) => quit(stream, found.pid()),
        Line::V1(link) => link.stop(found.pid()).then_some(()).ok_or_else(|| UNANSWERED.into()),
    }
}

fn stop_native(all: Option<Vec<crate::environments::EnvironmentId>>) -> Result<(), String> {
    let_go();
    // Through the core's own endpoint, which lets in this user's unconfined
    // processes alone (and an administrator, to stop it): `luna --stop-core`
    // is no shutdown for anyone who asks. A protocol-1 core is stopped the
    // way it listens, with its token.
    let Some(found) = discover().filter(Found::running) else {
        if all.is_some() && !crate::native::quit_names().is_empty() {
            quit_notice(unconfirmed(&crate::native::quit_names(), true, "No coordinator was running."));
        }
        return Ok(());
    };
    let local = || stop_found(&found, None);
    let Some(ids) = all else { return local() };
    let result = match greet(&found, ipc::QUIT_ROLE) {
        Ok((Line::Current(stream), core))
            if core.guest.is_none() && core.fingerprint == env!("LUNA_CORE_FP") && core.version == env!("CARGO_PKG_VERSION") =>
        {
            quit_with_guests(stream, found.pid(), json!(ids), Duration::from_secs(16), || local().is_ok())
        }
        _ => Err((local().is_ok(), "No matching coordinator.".into())),
    };
    match result {
        Ok(true) => Ok(()),
        other => {
            let (stopped, why) = other.err().unwrap_or_else(|| (false, "This PC did not confirm exit.".into()));
            quit_notice(unconfirmed(&crate::native::quit_names(), stopped, &why));
            if stopped {
                Ok(())
            } else {
                Err(why)
            }
        }
    }
}

pub fn core_state() -> LinkState {
    link().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Stops the core this window met last, whatever its build — its sessions quit
/// and resume in the new one — and starts one of this build. `revision`: that
/// of the state the restart was offered on (the native window's banner);
/// nothing happens once the link has moved on from it, as a core that came
/// back meanwhile is not one to stop. The page passes none.
///
/// That core alone: the person was asked about it, and told what ends with it.
/// With it gone already, nothing is stopped, and another found in its place is
/// attached to, or shown as it is (`meet`).
///
/// Nor while an install holds the core (`hold_for_install`): the installer is
/// to replace the one the sessions were stopped in. Once the window is up,
/// every replacement of the core this side starts comes through here
/// (`start` runs once, at setup; `rejoin` goes back to the same core).
pub fn core_restart(revision: Option<u64>) {
    let Some(Restart { core }) = admit_restart(revision) else { return };
    std::thread::spawn(|| {
        // The page's calls wait for the new core rather than fail meanwhile.
        set(LinkState { state: "starting", ..Default::default() });
        let_go();
        let refused = core.zip(discover().filter(Found::running)).and_then(|(core, found)| {
            let why = stop_found(&found, Some(&core)).err()?;
            Some(Refused { core, why })
        });
        connect(refused, false);
    });
}

/// A restart let through (`admit_restart`).
struct Restart {
    /// The core it is for: the last one met by the state it was asked in.
    core: Option<CoreId>,
}

/// Whether a restart asked for state `revision` goes ahead (`core_restart`):
/// one at a time, for the state still current, and none while an install
/// holds the core. Decided under the link's lock, which a hold is taken
/// under too, and the hold's: a restart admitted first is seen by the
/// install's check (`CoreHold::check`), one asked after the hold is refused.
/// Which core it is for is read there as well.
fn admit_restart(revision: Option<u64>) -> Option<Restart> {
    let _taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
    let link = link().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(asked) = revision.filter(|&r| r != link.revision) {
        crate::log::info("core", &format!("a restart asked for state {asked} is not done: the link is at state {} now", link.revision));
        return None;
    }
    // Not waited for: the hold's lock is kept while an installer starts
    // (`Checked`), which may wait on a UAC prompt, and the link's lock is
    // held here.
    let held = match HELD.try_lock() {
        Ok(held) => held,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            crate::log::warn("core", "a restart is not done while an update's installer is starting");
            return None;
        }
    };
    if let Some(core) = held.as_ref() {
        crate::log::warn("core", &format!("a restart is not done while an update is being installed for core pid {}", core.pid));
        return None;
    }
    // Under both locks, so no state and no hold comes between the checks and this.
    let core = KNOWN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|k| k.core.clone());
    (!RESTARTING.swap(true, Ordering::SeqCst)).then_some(Restart { core })
}

/// The core an install is for, from the install's admission until its
/// installer has started (and Luna ends) or it is off (`CoreHold`): no
/// restart is admitted meanwhile (`admit_restart`), nor a way back to
/// another core (`make_current`). Set under the link's lock; its own lock is
/// kept from the install's last check until its installer has started
/// (`Checked`), and every connection is made current under it.
static HELD: Mutex<Option<CoreId>> = Mutex::new(None);

/// An install's hold on the core (`hold_for_install`): let go as it is
/// dropped, unless the installer has it (`handed_off`).
pub(crate) struct CoreHold {
    core: CoreId,
    handed_off: bool,
}

/// The install's last check passed (`CoreHold::check`): while this is kept,
/// no connection is made the current one and no restart is admitted. Kept
/// until the installer has started (`updater::install`).
pub(crate) struct Checked {
    _held: std::sync::MutexGuard<'static, Option<CoreId>>,
}

/// From here until the hold is dropped or handed off, no restart of the core
/// is admitted, nor a way back to another core. `core`: the one the window
/// stopped the sessions in, or kept them in. Refused while another install
/// holds it.
pub(crate) fn hold_for_install(core: CoreId) -> Result<CoreHold, String> {
    let _link = link().lock().unwrap_or_else(|e| e.into_inner());
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_some() {
        return Err("an update is being installed".into());
    }
    *held = Some(core.clone());
    Ok(CoreHold { core, handed_off: false })
}

impl CoreHold {
    /// Right before the installer starts, its own checks done: the core
    /// connected now is the one held, and no restart admitted before the
    /// hold is under way; else `CORE_CHANGED`. The same core found again
    /// after it let the window go (`rejoin`) is the one; one replaced, or
    /// still being found, is not. What it gives keeps it so until the
    /// installer has started (`Checked`): no other core comes between.
    pub(crate) fn check(&self) -> Result<Checked, String> {
        let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let live = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|c| c.core.clone());
        if RESTARTING.load(Ordering::SeqCst) || live.as_ref() != Some(&self.core) {
            let now = live.map_or_else(|| "none".to_owned(), |c| format!("pid {}", c.pid));
            let why = format!("install not started: it is for core pid {}, and the core connected now is {now}", self.core.pid);
            crate::log::warn("updater", &why);
            return Err(CORE_CHANGED.into());
        }
        Ok(Checked { _held: held })
    }

    /// The installer has started: the hold stays until Luna ends.
    pub(crate) fn handed_off(mut self) {
        self.handed_off = true;
    }
}

impl Drop for CoreHold {
    fn drop(&mut self) {
        if !self.handed_off {
            let _link = link().lock().unwrap_or_else(|e| e.into_inner());
            *HELD.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

/// The window passes on only the commands the core lists for it, each on its
/// own lane (`corecmd::COMMANDS`): the protocol's `shutdown`
/// and `info`, and a command sent on the wrong lane, stop here.
fn passes(cmd: &str, on: corecmd::Lane) -> Result<(), String> {
    match corecmd::lane(cmd) {
        Some(lane) if lane == on => Ok(()),
        _ => Err(format!("the window does not pass {cmd:?} on to the core")),
    }
}

/// Keystrokes, resizes and the window's light or dark: handed to the
/// connection's writer in the order they come, and not waited on, written or answered. Sync, so the window's
/// sends keep their order; the write is the writer's (`Conn`).
pub fn core_send(cmd: String, args: Value) -> Result<(), String> {
    passes(&cmd, corecmd::Lane::Send)?;
    let (_taking, conn) = {
        let _activity = luna_window::diagnostics::doing(luna_window::diagnostics::Activity::LinkLock);
        let _time = crate::diagnostics::time("lock-wait", "native-link");
        let taking = TAKING.lock().unwrap_or_else(|e| e.into_inner());
        let conn = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("the core is not running")?;
        (taking, conn)
    };
    check_connection(Some(&conn))?;
    let id = luna_window::diagnostics::keys::wire_id(&cmd);
    let frame = ipc::encode(ipc::SEND, &Req { id, cmd, args }).map_err(|e| e.to_string())?;
    conn.send(frame)
}

/// The link as a test sets it (a connection to a core of the test's, a
/// restart admitted), for the tests here and the install's (native/desktop.rs):
/// they share the link's state, so they take turns, and each finds it and
/// leaves it with no connection, no restart and no hold.
#[cfg(test)]
pub(crate) mod test_link {
    use super::*;

    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// A core of the test's, told from another by `pid`.
    pub(crate) fn core_id(pid: u32) -> CoreId {
        CoreId { pid, started: 1_763_500_000_000, build: "test".into() }
    }

    pub(crate) struct TestLink {
        _turn: std::sync::MutexGuard<'static, ()>,
    }

    impl TestLink {
        pub(crate) fn new() -> TestLink {
            let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            clear();
            TestLink { _turn: turn }
        }

        /// A connection to `core` made the current one, as `connect` makes
        /// a new core's; nothing is written anywhere.
        pub(crate) fn connect(&self, core: Option<CoreId>) {
            assert!(make_current(&Conn::over(io::sink(), core), false));
        }

        pub(crate) fn connect_coordinator(&self) {
            let conn = Conn::on_target(io::sink(), OUT_MAX, None, Default::default(), Some("a".repeat(32)), true);
            assert!(make_current(&conn, false));
        }

        pub(crate) fn answer_next(&self, answer: Result<Value, String>) {
            let conn = CURRENT.lock().unwrap().clone().expect("a coordinator connection");
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                let sender = {
                    let mut pending = conn.pending.lock().unwrap();
                    let pending = pending.as_mut().expect("the coordinator is open");
                    pending.keys().next().cloned().and_then(|key| pending.remove(&key))
                };
                if let Some(sender) = sender {
                    sender.send(answer).unwrap();
                    return;
                }
                assert!(std::time::Instant::now() < deadline, "nothing was asked");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// A way back to `core` (`rejoin`), as `connect` makes it current:
        /// whether it was.
        pub(crate) fn rejoin(&self, core: CoreId) -> bool {
            make_current(&Conn::over(io::sink(), Some(core)), true)
        }

        /// The core of the connection in use.
        pub(crate) fn current(&self) -> Option<CoreId> {
            CURRENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|c| c.core.clone())
        }

        /// The link's state as `core_state` gives it: up to `core`, or down
        /// with none.
        pub(crate) fn state(&self, core: Option<Welcome>) {
            let state = if core.is_some() { "up" } else { "down" };
            set(LinkState { state, core, ..Default::default() });
        }

        /// No connection in use, as while the way back is tried.
        pub(crate) fn lose(&self) {
            *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }

        /// A restart asked for the state current now: what `core_restart`
        /// decides, with no thread started.
        pub(crate) fn restart(&self) -> bool {
            admit_restart(None).is_some()
        }

        /// The restart admitted is over (`connect` lets go of it).
        pub(crate) fn restarted(&self) {
            RESTARTING.store(false, Ordering::SeqCst);
        }
    }

    impl Drop for TestLink {
        fn drop(&mut self) {
            clear();
        }
    }

    fn clear() {
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        RESTARTING.store(false, Ordering::SeqCst);
        *HELD.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *KNOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::test_link::{core_id, TestLink};
    use super::*;

    /// A core that ends while the window is open is waited for: a process
    /// nobody has waited for still answers to its pid.
    #[cfg(unix)]
    #[test]
    fn a_core_that_ends_leaves_no_zombie() {
        let pid = spawn_reaped(std::process::Command::new("true")).unwrap() as libc::pid_t;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        // SAFETY: signal 0 only asks whether the pid is there.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(std::time::Instant::now() < deadline, "the core's process was left unreaped");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_native_read_before_startup_waits_for_the_first_connection() {
        use luna_window::Host;
        let link = TestLink::new();
        for reconnect in [false, true] {
            link.lose();
            set(LinkState { state: "starting", ..Default::default() });
            let result = crate::native::NativeHost::default().call(luna_window::cmd::LIST_ACCOUNTS, json!({}));
            link.connect(Some(core_id(1)));
            answer(&current(), json!([]));
            if reconnect {
                link.connect(Some(core_id(1)));
            }
            let expected = if reconnect { Err("the core attachment changed".into()) } else { Ok(json!([])) };
            assert_eq!(futures::executor::block_on(result), expected);
        }
        link.state(None);
    }

    #[test]
    fn slow_guest_cancellation_leaves_the_native_reader_usable() {
        let _link = TestLink::new();
        let conn = Conn::on_target(io::sink(), OUT_MAX, None, Default::default(), None, true);
        assert!(make_current(&conn, false));
        let id = crate::environments::EnvironmentId::try_from("a".repeat(32)).unwrap();
        let cancel = crate::environments::coordinator::Operation::Cancel { id, generation: 1, incarnation: "b".repeat(32) };
        assert!(coordinate(cancel).unwrap_err().contains("no answer"));
        assert!(!conn.ended());
        assert!(conn.pending.lock().unwrap().as_ref().unwrap().is_empty());
        assert!(core_send("write_session".into(), json!({"id":"native","data":"x"})).is_ok());
    }

    #[test]
    fn native_eof_releases_a_full_inbox_before_rejoin() {
        let link = TestLink::new();
        let (mailbox, _inbox) = luna_window::mailbox();
        link.connect(Some(core_id(1)));
        let up = set(LinkState { state: "up", ..Default::default() });
        let reader = (mailbox.clone(), native_binding());
        let frame = ipc::encode(ipc::EVENT, &Event { event: luna_window::event::PTY_EXIT.into(), payload: json!({"id":"same"}) }).unwrap();
        let frames = frame.repeat(256);
        let mut stream = frames.as_slice();
        hold(&mut stream, &current(), up, Some(reader));
        assert!(stream.is_empty());
        assert!(link.rejoin(core_id(1)));
        let replacement = native_binding();
        assert!(mailbox.scoped_event(replacement, luna_window::event::PTY_EXIT, Value::Null, 1, || true));
        link.state(None);
    }

    #[test]
    fn native_attachment_does_not_send_to_a_replacement_connection_of_the_same_core() {
        let link = TestLink::new();
        let core = core_id(897);
        link.connect(Some(core.clone()));
        let originating = native_connection();
        link.connect(Some(core));
        let send = || core_send("write_session".into(), serde_json::json!({"id":"same-chat","data":"input"}));
        assert_eq!(for_native_attachment(Some(originating), send).unwrap_err(), "the core attachment changed");
        assert!(for_native_attachment(Some(native_connection()), send).is_ok());
    }

    /// The reason goes with the core that gave it, once. An elevated one has
    /// it as `error`, as one of another build does, not what is said anyway.
    #[test]
    fn a_refused_restart_is_told_with_the_core_that_refused_alone() {
        let core = |pid: u32| met(pid, 0);
        let refused = || Some(Refused { core: identity(&core(7)), why: "busy".into() });
        let mut once = refused();
        assert_eq!(refused_by(&mut once, &core(7)).as_deref(), Some("busy"));
        assert_eq!(refused_by(&mut once, &core(7)), None);
        assert_eq!(refused_by(&mut refused(), &core(8)), None, "another core came up since");
        assert_eq!(refused_by(&mut refused(), &met(7, 1)), None, "another took its pid since");

        let stays = elevated(Some(core(7)), "started as administrator".into(), &mut refused());
        assert_eq!((stays.state, stays.error.as_deref()), ("elevated", Some("busy")));
        assert_eq!(elevated(Some(core(8)), "started as administrator".into(), &mut refused()).error, None);
        assert_eq!(elevated(Some(core(7)), "started as administrator".into(), &mut None).error, None);
        assert_eq!(elevated(None, "started as administrator".into(), &mut None).error.as_deref(), Some("started as administrator"));
    }

    /// What a core of `pid` started at `started` says of itself.
    fn met(pid: u32, started: u64) -> Welcome {
        serde_json::from_value(json!({
            "pid": pid, "version": "0.0.0", "build": "b", "fingerprint": "f", "started": started, "sessions": 2
        }))
        .unwrap()
    }

    /// A restart is for the core the window met last, by the state it is
    /// asked in, with the link down as well.
    #[test]
    fn a_restart_is_for_the_core_met_last() {
        let link = TestLink::new();
        assert!(admit_restart(None).is_some_and(|r| r.core.is_none()), "none met yet");
        RESTARTING.store(false, Ordering::SeqCst);
        link.state(Some(met(7, 1)));
        link.state(Some(met(8, 2)));
        link.state(None);
        let restart = admit_restart(Some(core_state().revision)).expect("the state is current");
        assert_eq!(restart.core, Some(identity(&met(8, 2))));
    }

    /// The core that is there by then is stopped only if it is the one asked
    /// about: one started since hears a hello and nothing else.
    #[test]
    fn a_restart_stops_the_core_it_is_for_and_no_other() {
        let asked = |pid, started| CoreId { pid, started, build: "f6d9636".into() };
        for (only, heard) in [
            (Some(asked(1, 0)), &["hello", "shutdown"][..]),
            (Some(asked(2, 0)), &["hello"]),
            (Some(asked(1, 5)), &["hello"]),
            (None, &["hello", "shutdown"]),
        ] {
            let old = v1::tests::old_core(2);
            assert_eq!(stop_found(&Found::V1(old.found.clone()), only.as_ref()), Ok(()));
            assert_eq!(*old.heard.lock().unwrap(), heard, "{only:?}");
        }
        // One that lets nobody in: a refusal of the core asked about alone.
        let silent = v1::tests::old_core(2);
        let me = std::process::id();
        let found = Found::V1(ipc::LegacyDiscovery { pid: me, token: "another".into(), ..silent.found.clone() });
        assert!(stop_found(&found, Some(&asked(me, 0))).is_err());
        assert_eq!(stop_found(&found, Some(&asked(me + 1, 0))), Ok(()));
    }

    /// What a restart meets after its stop is never stopped too, idle or not:
    /// it is shown for the person to decide on.
    #[test]
    fn a_core_met_after_a_restart_is_shown_and_not_stopped() {
        let other = v1::tests::old_core(0);
        let found = Found::V1(other.found.clone());
        assert!(matches!(meet(&found, false, false), Met::Done(Attached::Foreign(_))));
        assert!(matches!(meet(&found, true, false), Met::Done(Attached::Elevated { core: Some(_), .. })));
        assert_eq!(*other.heard.lock().unwrap(), ["hello", "hello"]);
    }

    /// The link says that the last core has exited only where the system does:
    /// not while its process runs, nor where nothing is known of it.
    #[test]
    fn a_core_down_is_gone_only_once_its_process_is() {
        let link = TestLink::new();
        link.state(None);
        assert!(!core_state().gone, "none met yet");
        link.state(Some(met(std::process::id(), 1)));
        link.state(None);
        assert!(!core_state().gone, "its process runs");
        let process = |at: fn(u64) -> Option<u64>| {
            let mut known = KNOWN.lock().unwrap();
            let known = known.as_mut().unwrap();
            known.process = at(known.process.expect("its own start"));
        };
        process(|started| Some(started + 1));
        link.state(None);
        assert!(core_state().gone, "the pid is another's now");
        process(|_| None);
        link.state(None);
        assert!(!core_state().gone, "its start was never read");
    }

    /// Every state set is numbered after the one before it, and a restart
    /// asked for a state the link has moved on from starts nothing.
    #[test]
    fn states_are_numbered_and_a_restart_for_a_past_one_does_nothing() {
        let _link = TestLink::new();
        let before = core_state().revision;
        set(LinkState { state: "down", ..Default::default() });
        let after = core_state().revision;
        assert!(after > before);
        core_restart(Some(after - 1));
        assert!(!RESTARTING.load(Ordering::SeqCst));
        assert_eq!(core_state().revision, after, "nothing was set");
        let sent = crate::emit::sent_for_test("core://state");
        assert!(sent.iter().any(|v| v["revision"] == after && v["state"] == "down"), "the event carries it");
    }

    /// A pipe end whose writes wait until `open`, as a core that is not
    /// reading holds them, or fail at once with `fail`.
    struct Pipe {
        open: Arc<(Mutex<bool>, std::sync::Condvar)>,
        got: Arc<Mutex<Vec<u8>>>,
        fail: bool,
    }

    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.fail {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "gone"));
            }
            let (lock, cv) = &*self.open;
            let _open = cv.wait_while(lock.lock().unwrap(), |open| !*open).unwrap();
            self.got.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Keystrokes are handed over, never written by the caller: a core that
    /// is not reading holds none of them, and they go out in the order sent.
    #[test]
    fn a_send_never_waits_on_the_write_and_frames_keep_their_order() {
        let open = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let got = Arc::new(Mutex::new(Vec::new()));
        let conn = Conn::over(Pipe { open: Arc::clone(&open), got: Arc::clone(&got), fail: false }, None);
        let started = std::time::Instant::now();
        for frame in [b"one ".to_vec(), b"two ".to_vec(), b"three".to_vec()] {
            conn.send(frame).unwrap();
        }
        assert!(started.elapsed() < Duration::from_secs(1), "handed over, not written");
        assert!(got.lock().unwrap().is_empty(), "the pipe holds them");
        *open.0.lock().unwrap() = true;
        open.1.notify_all();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while got.lock().unwrap().len() < 13 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(&got.lock().unwrap()[..], b"one two three");
    }

    /// A core that does not read: past the bound each frame is refused with
    /// an error, and so is every one after until all that waited is written;
    /// what went out went in order, with no gap.
    #[test]
    fn past_its_bound_input_is_refused_until_the_writer_has_caught_up() {
        let open = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let got = Arc::new(Mutex::new(Vec::new()));
        let conn = Conn::over_bounded(Pipe { open: Arc::clone(&open), got: Arc::clone(&got), fail: false }, 10, None);
        conn.send(b"aaaa".to_vec()).unwrap();
        conn.send(b"bbbb".to_vec()).unwrap();
        let refused = conn.send(b"cccc".to_vec()).unwrap_err();
        assert!(refused.contains("not taking input"), "{refused}");
        assert!(conn.send(b"d".to_vec()).is_err(), "nothing slips in behind a refusal");
        *open.0.lock().unwrap() = true;
        open.1.notify_all();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while conn.backlog.waiting() > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        conn.send(b"eeee".to_vec()).unwrap();
        while got.lock().unwrap().len() < 12 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(&got.lock().unwrap()[..], b"aaaabbbbeeee");
        // One frame larger than the bound goes when nothing waits.
        conn.send(vec![b'f'; 64]).unwrap();
    }

    /// A request bounded in time is given up once the time is over, on a
    /// connection that takes it and never answers, and its pending entry
    /// goes with it: nothing waits behind it.
    #[test]
    fn a_bounded_request_gives_up_and_leaves_nothing_pending() {
        let open = Arc::new((Mutex::new(true), std::sync::Condvar::new()));
        let conn = Conn::over(Pipe { open, got: Arc::default(), fail: false }, None);
        let started = std::time::Instant::now();
        let err = ask(&conn, "sessions_meta".into(), Value::Null, Some(Duration::from_millis(100))).unwrap_err();
        assert!(err.contains("no answer from the core within 100 ms"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(conn.pending.lock().unwrap().as_ref().unwrap().is_empty(), "its entry is gone");
    }

    /// A write that fails ends the connection: who waits on an answer hears
    /// so, and nothing is taken after.
    #[test]
    fn a_failed_write_tells_the_waiting_and_takes_nothing_more() {
        let conn = Conn::over(Pipe { open: Arc::default(), got: Arc::default(), fail: true }, None);
        let (tx, rx) = channel();
        conn.pending.lock().unwrap().as_mut().unwrap().insert(conn.key(1), tx);
        conn.send(b"frame".to_vec()).unwrap();
        let heard = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(heard.unwrap_err().contains("not reachable"));
        assert!(conn.pending.lock().unwrap().is_none(), "no request let in after");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while conn.send(b"more".to_vec()).is_ok() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(conn.send(b"more".to_vec()).is_err(), "the writer is gone");
    }

    /// The connection in use.
    fn current() -> Arc<Conn> {
        CURRENT.lock().unwrap().clone().expect("a connection")
    }

    /// Waits for a request to be asked on `conn`.
    fn asked(conn: &Conn) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while conn.pending.lock().unwrap().as_ref().is_some_and(HashMap::is_empty) {
            assert!(std::time::Instant::now() < deadline, "nothing was asked");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Answers the request asked on `conn`, as the core would.
    fn answer(conn: &Conn, answer: Value) {
        asked(conn);
        let mut pending = conn.pending.lock().unwrap();
        let pending = pending.as_mut().unwrap();
        let id = pending.keys().next().unwrap().clone();
        pending.remove(&id).unwrap().send(Ok(answer)).unwrap();
    }

    /// Ends `conn` once a request is asked on it, as `hold` does when the
    /// core's end closes: whoever waits hears that the core stopped.
    fn end(conn: &Conn) {
        asked(conn);
        for (_, tx) in conn.pending.lock().unwrap().take().into_iter().flatten() {
            let _ = tx.send(Err("the core stopped".into()));
        }
    }

    /// The window's stop, confirmed for `core` with nothing to stop there.
    fn stop_in(core: CoreId) -> std::thread::JoinHandle<Result<Value, String>> {
        std::thread::spawn(move || stop_all_sessions("stop_all_sessions".into(), json!({ "core": core, "confirmed": [] })))
    }

    fn stop() -> std::thread::JoinHandle<Result<Value, String>> {
        stop_in(core_id(1))
    }

    /// From an install's hold on the core until it is let go no restart is
    /// admitted, nor a second hold; one handed to the installer stays.
    #[test]
    fn an_install_holds_the_core_against_a_restart_until_it_is_let_go() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let held = hold_for_install(core_id(1)).unwrap();
        assert!(!link.restart(), "held");
        assert!(!RESTARTING.load(Ordering::SeqCst));
        assert!(hold_for_install(core_id(1)).is_err(), "one install at a time");
        assert_eq!(held.check().err(), None);
        drop(held);
        assert!(link.restart(), "let go");
        link.restarted();
        hold_for_install(core_id(1)).unwrap().handed_off();
        assert!(!link.restart(), "the installer has it: held until Luna ends");
    }

    /// A restart admitted before the hold, still under way or done with
    /// another core up, is refused as the installer is about to start.
    #[test]
    fn a_restart_admitted_before_the_hold_is_refused_at_the_installers_start() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        assert!(link.restart());
        let held = hold_for_install(core_id(1)).unwrap();
        assert_eq!(held.check().err(), Some(CORE_CHANGED.to_owned()), "under way, the old core still connected");
        *CURRENT.lock().unwrap() = None;
        assert_eq!(held.check().err(), Some(CORE_CHANGED.to_owned()), "the new core being found");
        link.restarted();
        link.connect(Some(core_id(2)));
        assert_eq!(held.check().err(), Some(CORE_CHANGED.to_owned()), "another core up");
    }

    /// The installer starts only while the core connected is the one held:
    /// not another one come up after the hold, nor while none is; the same
    /// core found again after it let the window go (`rejoin`) is the one.
    #[test]
    fn the_installer_starts_only_under_the_core_held() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let held = hold_for_install(core_id(1)).unwrap();
        link.connect(Some(core_id(2)));
        assert_eq!(held.check().err(), Some(CORE_CHANGED.to_owned()));
        *CURRENT.lock().unwrap() = None;
        assert_eq!(held.check().err(), Some(CORE_CHANGED.to_owned()));
        link.connect(Some(core_id(1)));
        assert_eq!(held.check().err(), None);
    }

    /// The sessions' stop answers with the core that stopped them.
    #[test]
    fn the_stop_answers_with_the_core_that_stopped_the_sessions() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let stopping = stop();
        answer(&current(), json!(2));
        assert_eq!(stopping.join().unwrap(), Ok(json!({ "stopped": 2, "core": core_id(1) })));
    }

    /// A stop goes to the core its confirmation named alone: not to another
    /// connected now, nor to another that comes up while the link is
    /// starting, nor anywhere where it names none. Nothing is asked, and the
    /// window hears `CORE_CHANGED`, which has it ask the person again.
    #[test]
    fn a_stop_goes_to_the_core_it_was_confirmed_for_alone() {
        let link = TestLink::new();
        link.connect(Some(core_id(2)));
        assert_eq!(stop_in(core_id(1)).join().unwrap(), Err(CORE_CHANGED.to_owned()), "another core connected");
        assert!(current().pending.lock().unwrap().as_ref().unwrap().is_empty(), "not asked");

        link.lose();
        set(LinkState { state: "starting", ..Default::default() });
        let stopping = stop_in(core_id(1));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!stopping.is_finished(), "waits for the core being found");
        link.connect(Some(core_id(3)));
        assert_eq!(stopping.join().unwrap(), Err(CORE_CHANGED.to_owned()), "another core came up");
        assert!(current().pending.lock().unwrap().as_ref().unwrap().is_empty(), "not asked");

        link.connect(Some(core_id(1)));
        let nowhere = stop_all_sessions("stop_all_sessions".into(), json!({ "core": null, "confirmed": [] }));
        assert_eq!(nowhere, Err(CORE_CHANGED.to_owned()), "confirmed for no core");
        assert!(current().pending.lock().unwrap().as_ref().unwrap().is_empty(), "not asked");
        set(LinkState { state: "down", ..Default::default() });
    }

    /// The core is asked to stop what was confirmed and nothing else of the
    /// window's ask.
    #[test]
    fn the_core_is_handed_the_sessions_confirmed() {
        let (core, args) = stop_for(json!({ "core": core_id(1), "confirmed": ["c-1", "h-2"] })).unwrap();
        assert_eq!((core, args), (core_id(1), json!({ "confirmed": ["c-1", "h-2"] })));
        assert!(stop_for(json!({ "core": core_id(1) })).unwrap_err().starts_with("bad arguments"), "none said is no consent");
    }

    #[test]
    fn update_call_off_does_not_release_a_replacement_core() {
        let link = TestLink::new();
        link.connect(Some(core_id(2)));
        assert_eq!(call_off_update("update_called_off".into(), json!({"core":core_id(1)})), Err(CORE_CHANGED.to_owned()));
        assert!(current().pending.lock().unwrap().as_ref().unwrap().is_empty(), "replacement was not asked");
        let call = std::thread::spawn(|| call_off_update("update_called_off".into(), json!({"core":core_id(2)})));
        answer(&current(), Value::Null);
        assert_eq!(call.join().unwrap(), Ok(Value::Null));
    }

    /// A stop whose connection ended before its answer is asked again of the
    /// same core found again, and of no other, nor once the update was called
    /// off.
    #[test]
    fn a_stop_whose_connection_ended_is_asked_again_of_the_same_core_alone() {
        let link = TestLink::new();
        for (again, called_off, asked_again) in [(core_id(1), false, true), (core_id(2), false, false), (core_id(1), true, false)] {
            link.connect(Some(core_id(1)));
            let lost = current();
            let stopping = stop();
            asked(&lost);
            if called_off {
                update_called_off();
            }
            link.connect(Some(again.clone()));
            let back = current();
            end(&lost);
            if asked_again {
                answer(&back, json!(3));
                assert_eq!(stopping.join().unwrap(), Ok(json!({ "stopped": 3, "core": core_id(1) })));
            } else {
                assert_eq!(stopping.join().unwrap(), Err("the core stopped".to_owned()), "{again:?}, called off: {called_off}");
                assert!(back.pending.lock().unwrap().as_ref().unwrap().is_empty(), "not asked again");
            }
        }
    }

    /// A call off that comes before the stop is asked, as it begins or while
    /// it waits for its core, leaves it unasked: no stop goes out after one.
    #[test]
    fn a_stop_called_off_before_it_is_asked_is_never_asked() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let since = *STOPS_CALLED_OFF.lock().unwrap();
        update_called_off();
        let refused = stop_since("stop_all_sessions".into(), json!({ "core": core_id(1), "confirmed": [] }), since);
        assert_eq!(refused, Err("the update was called off".to_owned()));
        assert!(current().pending.lock().unwrap().as_ref().unwrap().is_empty(), "not asked");
    }

    /// While an install holds the core, a way back (`rejoin`) to another core
    /// is not taken, the same core's is; once the hold is let go, any is.
    /// One handed to the installer holds until Luna ends.
    #[test]
    fn a_way_back_to_another_core_waits_for_the_install_to_be_off() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let held = hold_for_install(core_id(1)).unwrap();
        link.lose();
        assert!(!link.rejoin(core_id(2)), "another core, held");
        assert_eq!(link.current(), None);
        assert!(link.rejoin(core_id(1)), "the same core");
        assert!(held.check().is_ok());
        link.lose();
        drop(held);
        assert!(link.rejoin(core_id(2)), "let go");
        hold_for_install(core_id(2)).unwrap().handed_off();
        link.lose();
        assert!(!link.rejoin(core_id(3)), "handed off");
    }

    /// From the install's last check until the installer has started
    /// (`Checked` dropped), no connection is made the current one and no
    /// restart is admitted, the restart refused at once rather than waited.
    #[test]
    fn no_core_comes_between_the_last_check_and_the_installers_start() {
        let link = TestLink::new();
        link.connect(Some(core_id(1)));
        let held = hold_for_install(core_id(1)).unwrap();
        let checked = held.check().unwrap();
        assert!(!link.restart(), "refused while the installer starts");
        let (tx, made) = channel();
        let connecting = std::thread::spawn(move || {
            make_current(&Conn::over(io::sink(), Some(core_id(2))), false);
            tx.send(()).unwrap();
        });
        assert!(made.recv_timeout(Duration::from_millis(200)).is_err(), "made current while the installer starts");
        assert_eq!(link.current(), Some(core_id(1)));
        drop(checked);
        made.recv_timeout(Duration::from_secs(5)).expect("made current once the installer has started");
        connecting.join().unwrap();
        assert_eq!(link.current(), Some(core_id(2)));
    }

    #[test]
    fn the_window_passes_on_nothing_the_core_does_not_list() {
        // Refused before any core is looked for. Passed on, the protocol's own
        // commands would stop the core or answer for it, and a command on the
        // wrong lane would run unanswered or be waited on. A call's lane is
        // checked by the window's dispatch (native.rs) before `request`.
        let refused = |r: Result<(), String>| r.is_err_and(|e| e.contains("does not pass"));
        for cmd in ["shutdown", "info", "hello", "", "ensure_claude_session", "kill_session"] {
            assert!(refused(core_send(cmd.into(), Value::Null)), "core_send {cmd}");
        }
        for cmd in ["shutdown", "info", "hello", "", "write_session", "resize_session", "nope"] {
            assert!(refused(passes(cmd, corecmd::Lane::Call)), "a call of {cmd}");
        }
        assert!(passes("write_session", corecmd::Lane::Send).is_ok());
        assert!(passes("ensure_codex_session", corecmd::Lane::Call).is_ok());
    }

    fn core(fingerprint: &str, sessions: usize, refused: Option<&str>) -> Welcome {
        Welcome {
            incarnation: None,
            pid: 1,
            version: "0".into(),
            build: "b".into(),
            fingerprint: fingerprint.into(),
            started: 0,
            sessions,
            left_only: 0,
            stopped_for_update: false,
            refused: refused.map(String::from),
            guest: None,
            codex_sandbox_available: None,
            maintenance: 0,
            environment_work: false,
        }
    }

    #[test]
    fn a_different_build_winning_startup_without_an_incarnation_is_foreign() {
        let result = startup_hello(None, core("other-build", 1, None));
        assert!(matches!(result, Ok(Some(Attached::Foreign(_)))));
    }

    #[test]
    fn a_matching_build_requires_the_incarnation_published_in_discovery() {
        let ours = || core(env!("LUNA_CORE_FP"), 1, None);
        let welcome = |id: &str| Welcome { incarnation: Some(id.repeat(32)), ..ours() };
        assert!(startup_hello(None, ours()).is_err());
        assert!(startup_hello(Some("a".repeat(32)), welcome("b")).is_err());
        assert!(matches!(startup_hello(Some("a".repeat(32)), welcome("a")), Ok(Some(Attached::Ours(_, _)))));
    }

    fn startup_hello(incarnation: Option<String>, mut welcome: Welcome) -> Result<Option<Attached>, String> {
        let endpoint = crate::endpoint::tests::test_name();
        let listener = crate::endpoint::Listener::bind(&endpoint).unwrap();
        let pid = std::process::id();
        welcome.pid = pid;
        let server = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            stream.set_read_timeout(Some(HELLO_WAIT)).unwrap();
            let req: Req = ipc::recv(&mut stream, ipc::REQ).unwrap();
            assert_eq!(req.cmd, "hello");
            ipc::send(&mut stream, ipc::RES, &Res { id: req.id, ok: Some(json!(welcome)), err: None }).unwrap();
            // Keep the server end open until the client has read the reply.
            stream
        });
        let found = Found::Current(Discovery {
            incarnation,
            pid,
            created_ms: 0,
            #[cfg(target_os = "linux")]
            start_ticks: None,
            #[cfg(target_os = "linux")]
            boot_id: None,
            proto: ipc::PROTO,
            endpoint,
        });
        let result = after_launch(&found, false, true);
        drop(server.join().unwrap());
        result
    }

    #[test]
    fn coordinator_requires_the_windows_release_even_with_an_equal_fingerprint() {
        let mut old = core(env!("LUNA_CORE_FP"), 2, None);
        assert_eq!(verdict(&old, false, false), Verdict::Attach);
        assert!(!same_release(&old));
        old.version = env!("CARGO_PKG_VERSION").into();
        assert!(same_release(&old));
    }

    #[test]
    fn maintenance_prevents_automatic_replacement_even_without_sessions() {
        let other = Welcome { environment_work: true, ..core("different", 0, None) };
        assert_eq!(verdict(&other, false, false), Verdict::Foreign);
        let leftovers = Welcome { sessions: 1, left_only: 1, stopped_for_update: true, ..other };
        assert_eq!(verdict(&leftovers, false, false), Verdict::Foreign);
    }

    #[test]
    fn a_core_run_as_administrator_is_never_worked_with() {
        let ours = env!("LUNA_CORE_FP");
        // Of this very build, and elevated by its token: an older core says
        // nothing of it, so the window's own look is what counts.
        assert_eq!(verdict(&core(ours, 2, None), true, false), Verdict::Elevated, "sessions in it: the person restarts it");
        assert_eq!(verdict(&core(ours, 0, None), true, false), Verdict::Replace, "none: replaced at once");
        assert_eq!(verdict(&core("0000000000000000", 3, None), true, false), Verdict::Elevated);
        // One that says so itself, whatever the window could read of its token.
        assert_eq!(verdict(&core(ours, 0, Some(crate::elevation::ADMIN)), false, false), Verdict::Replace);
    }

    #[test]
    fn a_core_whose_token_cannot_be_read_is_not_attached() {
        let ours = env!("LUNA_CORE_FP");
        assert!(counts_as_elevated(None), "unread is not ordinary");
        assert!(counts_as_elevated(Some(true)));
        assert!(!counts_as_elevated(Some(false)));
        // Of this very build and answering: still not worked with.
        assert_eq!(verdict(&core(ours, 2, None), counts_as_elevated(None), false), Verdict::Elevated);
        assert_eq!(verdict(&core(ours, 0, None), counts_as_elevated(None), false), Verdict::Replace);
    }

    #[test]
    fn a_core_that_is_not_elevated_is_judged_by_its_build() {
        let ours = env!("LUNA_CORE_FP");
        assert_eq!(verdict(&core(ours, 2, None), false, false), Verdict::Attach);
        assert_eq!(verdict(&core("0000000000000000", 2, None), false, false), Verdict::Foreign);
        assert_eq!(verdict(&core("0000000000000000", 0, None), false, false), Verdict::Replace);
    }

    /// After an update, the old core may have nothing in it but what idle
    /// helpers' turns left running (their CLI Claude Code's or Codex's alike):
    /// replaced as one with no sessions, its going ending those jobs. A pane or
    /// a helper's turn beside them is work to ask about, and so is any session
    /// of a core older than the count, which does not say what is left only.
    #[test]
    fn a_core_of_an_older_version_with_only_helpers_leftovers_is_replaced() {
        let other = |sessions, left_only| Welcome { left_only, stopped_for_update: true, ..core("0000000000000000", sessions, None) };
        assert_eq!(verdict(&other(2, 2), false, false), Verdict::ReplaceLeftOnly, "leftovers only");
        // No update stopped it: one left running by an install by hand beside it.
        assert_eq!(verdict(&Welcome { stopped_for_update: false, ..other(2, 2) }, false, false), Verdict::Foreign, "no update");
        assert_eq!(verdict(&other(3, 2), false, false), Verdict::Foreign, "a turn or a pane beside them");
        // Only the update of that core: not a newer version's, nor the same
        // version's built otherwise (a dev build), which nothing here stopped.
        let at = |version: &str| Welcome { version: version.into(), ..other(2, 2) };
        assert_eq!(verdict(&at(env!("CARGO_PKG_VERSION")), false, false), Verdict::Foreign, "same version");
        assert_eq!(verdict(&at("999.0.0"), false, false), Verdict::Foreign, "a newer version");
        assert_eq!(verdict(&at("0.0.1"), false, false), Verdict::ReplaceLeftOnly, "an older version");
        assert_eq!(verdict(&at("0.0.1"), false, true), Verdict::Foreign, "protocol 1, which says no such thing");
        // By semver's order: a beta is older than its release, so a beta's core
        // is the released window's to replace, and not the other way round.
        assert!(crate::cli::version_cmp("0.20.0-beta.1", "0.20.0").is_lt());
        assert!(crate::cli::version_cmp("0.20.0", "0.20.0-beta.1").is_gt());
        assert_eq!(verdict(&Welcome { left_only: 2, ..core(env!("LUNA_CORE_FP"), 2, None) }, false, false), Verdict::Attach);
        assert_eq!(verdict(&Welcome { left_only: 1, ..core(env!("LUNA_CORE_FP"), 1, None) }, true, false), Verdict::Elevated);
        let older: Welcome = serde_json::from_value(serde_json::json!({
            "pid": 1, "version": "0.19.0", "build": "b", "fingerprint": "0000000000000000", "started": 0, "sessions": 1
        }))
        .unwrap();
        assert_eq!((older.left_only, older.stopped_for_update), (0, false));
        assert_eq!(verdict(&older, false, false), Verdict::Foreign, "an older core's session is asked about, as ever");
    }

    #[test]
    fn refused_quit_retries_then_uses_local_stop_or_reconnects_on_timeout() {
        for accept in [false, true] {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let mut stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let server = std::thread::spawn(move || {
                let (mut peer, _) = listener.accept().unwrap();
                let mut tries = 0;
                loop {
                    let req: Req = ipc::recv(&mut peer, ipc::REQ).unwrap();
                    if req.cmd == "shutdown" {
                        assert!(!accept && tries >= 2);
                        assert_eq!(req.args, json!({"quit":true}));
                        break;
                    }
                    assert_eq!(req.cmd, "quit_all");
                    tries += 1;
                    let admitted = accept && tries == 2;
                    let reply = Res {
                        id: req.id,
                        ok: admitted.then(|| json!({"flush":true})),
                        err: (!admitted).then(|| "Waiting for work".into()),
                    };
                    ipc::send(&mut peer, ipc::RES, &reply).unwrap();
                    if admitted {
                        break;
                    }
                }
            });
            if accept {
                request_quit(&mut stream, json!([]), Duration::from_secs(3)).unwrap().unwrap();
            } else {
                assert!(matches!(
                    quit_with_guests(stream, u32::MAX - 7, json!([]), Duration::from_millis(550), || panic!()),
                    Err((true, _))
                ));
            }
            server.join().unwrap();
        }
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (_stall, _) = listener.accept().unwrap();
        assert!(matches!(quit_with_guests(stream, u32::MAX - 7, json!([]), Duration::from_millis(100), || true), Err((true, _))));
        let notice = unconfirmed(&["work".into(), "lab".into()], false, "timeout");
        assert!(notice.contains("This PC sessions may still be running") && notice.contains("work, lab"));
    }

    #[test]
    fn a_stop_only_quit_falls_back_to_local_shutdown_on_the_same_connection() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let server = std::thread::spawn(move || {
            let (mut peer, _) = listener.accept().unwrap();
            let req: Req = ipc::recv(&mut peer, ipc::REQ).unwrap();
            assert_eq!(req.cmd, "quit_all");
            ipc::send(&mut peer, ipc::RES, &Res { id: req.id, ok: None, err: Some(ipc::LOCAL_QUIT_ONLY.into()) }).unwrap();
            let local: Req = ipc::recv(&mut peer, ipc::REQ).unwrap();
            assert_eq!(local.cmd, "shutdown");
            assert_eq!(local.args, serde_json::json!({"quit":true}));
            ipc::send(&mut peer, ipc::RES, &Res { id: local.id, ok: None, err: Some("local refusal".into()) }).unwrap();
        });
        assert!(matches!(
            quit_with_guests(stream, u32::MAX - 7, json!([]), Duration::from_secs(2), || panic!("reuse the clean connection")),
            Err((false, _))
        ));
        server.join().unwrap();
    }

    /// A core asked to stop only if it holds nothing but what helpers' turns
    /// left looks again: one that refuses (a pane or a turn since its hello)
    /// is left running, not killed, and the window treats it as `Foreign`;
    /// one that agrees goes as any stop.
    #[test]
    fn a_core_that_refuses_a_stop_if_left_only_is_left_running() {
        let fake_core = |refuse: bool| {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let heard = std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                let req: Req = ipc::recv(&mut s, ipc::REQ).unwrap();
                let res = if refuse {
                    Res { id: req.id, ok: None, err: Some("the core has a session or a helper in a turn now".into()) }
                } else {
                    Res { id: req.id, ok: Some(Value::Null), err: None }
                };
                ipc::send(&mut s, ipc::RES, &res).unwrap();
                if refuse {
                    // Still there: the window must not wait on it to go.
                    std::thread::sleep(Duration::from_secs(2));
                }
                req
            });
            (std::net::TcpStream::connect(("127.0.0.1", port)).unwrap(), heard)
        };
        let (stream, heard) = fake_core(true);
        let started = std::time::Instant::now();
        // A pid no process has: were it killed, nothing would be.
        assert!(!stop_if_left_only(stream, u32::MAX - 7), "refused");
        assert!(started.elapsed() < Duration::from_secs(2), "not waited on to go");
        let req = heard.join().unwrap();
        assert_eq!((req.cmd.as_str(), &req.args), ("shutdown", &serde_json::json!({ "ifLeftOnly": true })));
        let (stream, heard) = fake_core(false);
        assert!(stop_if_left_only(stream, u32::MAX - 7), "gone");
        heard.join().unwrap();
        // Automatic replacement must never send the explicit Quit flag.
        let (stream, heard) = fake_core(false);
        assert!(super::stop(stream, u32::MAX - 7));
        assert_eq!(heard.join().unwrap().args, Value::Null);
        let (stream, heard) = fake_core(false);
        assert_eq!(quit(stream, u32::MAX - 7), Ok(()));
        let req = heard.join().unwrap();
        assert_eq!((req.cmd.as_str(), req.args), ("shutdown", serde_json::json!({"quit":true})));
        // A core held for an update can still refuse a plain stop.
        let (stream, heard) = fake_core(true);
        assert!(!super::stop(stream, u32::MAX - 7), "refused");
        heard.join().unwrap();
        // Refused to the person's Restart, it says why.
        let (stream, heard) = fake_core(true);
        assert_eq!(quit(stream, u32::MAX - 7).unwrap_err(), "the core has a session or a helper in a turn now");
        heard.join().unwrap();
    }

    /// A core of protocol 1 is another build's whatever it says of itself:
    /// never attached, left alone with sessions, replaced without.
    #[test]
    fn a_protocol_1_core_is_never_attached() {
        let ours = env!("LUNA_CORE_FP");
        assert_eq!(verdict(&core(ours, 2, None), false, true), Verdict::Foreign);
        assert_eq!(verdict(&core(ours, 0, None), false, true), Verdict::Replace);
        assert_eq!(verdict(&core(ours, 1, None), true, true), Verdict::Elevated);
    }

    /// A Luna 0.11 core, found by the token in its `core.json`, hears a
    /// hello and, when it has no session, a shutdown: nothing else, whatever
    /// the window would otherwise ask. With sessions it is left alone for the
    /// person to restart (the mismatch banner).
    #[test]
    fn a_protocol_1_core_hears_a_hello_and_a_shutdown_and_nothing_else() {
        let idle = v1::tests::old_core(0);
        assert!(matches!(meet(&Found::V1(idle.found.clone()), false, true), Met::Replaced));
        assert_eq!(*idle.heard.lock().unwrap(), ["hello", "shutdown"]);
        let hello = idle.hello.lock().unwrap().clone().expect("a hello with the token");
        assert_eq!((hello["proto"].as_u64(), hello["role"].as_str()), (Some(1), Some("ui")));

        let busy = v1::tests::old_core(2);
        match meet(&Found::V1(busy.found.clone()), false, true) {
            Met::Done(Attached::Foreign(core)) => assert_eq!((core.sessions, core.version.as_str()), (2, "0.11.0")),
            _ => panic!("a protocol-1 core with sessions is left for the person"),
        }
        assert_eq!(*busy.heard.lock().unwrap(), ["hello"]);

        // `--stop-core` and Restart reach it the same way.
        let stopped = v1::tests::old_core(3);
        let (line, _) = greet(&Found::V1(stopped.found.clone()), "ctl").expect("hello");
        line.stop(stopped.found.pid);
        assert_eq!(*stopped.heard.lock().unwrap(), ["hello", "shutdown"]);
    }

    /// The core is started with where its data and log are and nothing else:
    /// no secret on its command line, none in an environment of its own.
    #[test]
    fn the_core_is_started_with_no_secret() {
        let cmd = core_command(std::path::Path::new("luna-core.exe"));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let flags: Vec<&str> = args.iter().map(String::as_str).filter(|a| a.starts_with("--")).collect();
        assert_eq!(flags, ["--core", "--data-dir", "--log", "--window-exe"]);
        assert_eq!(args.len(), 7, "{args:?}");
        assert_eq!(
            cmd.get_envs().collect::<Vec<_>>(),
            [crate::environments::GUEST_ENV, crate::environments::GUEST_VOLUME].map(|key| (std::ffi::OsStr::new(key), None)),
            "only the guest startup markers are removed"
        );
    }

    /// The window speaks to the endpoint only if the core `core.json` names
    /// serves it: one served by any other process hears nothing at all.
    #[test]
    fn an_endpoint_served_by_another_process_hears_nothing() {
        let name = crate::endpoint::tests::test_name();
        let listener = crate::endpoint::Listener::bind(&name).unwrap();
        let (tx, heard) = channel();
        std::thread::spawn(move || {
            let server = listener.accept().unwrap();
            server.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut got = Vec::new();
            let _ = (&server).read_to_end(&mut got);
            let _ = tx.send(got);
        });
        // The server waiting for its client before the client comes: one that
        // came and went before it was waited for is no client at all.
        std::thread::sleep(Duration::from_millis(300));
        // This process serves it; the file names another.
        let found = Discovery {
            incarnation: None,
            pid: std::process::id() + 1,
            created_ms: 0,
            #[cfg(target_os = "linux")]
            start_ticks: None,
            #[cfg(target_os = "linux")]
            boot_id: None,
            proto: ipc::PROTO,
            endpoint: name,
        };
        let err = hello(&found, "ui").err().expect("refused");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        let got = heard.recv_timeout(Duration::from_secs(10)).expect("the server saw the connection");
        assert!(got.is_empty(), "nothing was said to it: {got:?}");
    }
}
