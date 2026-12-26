//! The pane's parser: a thread of its own that parses the session's output
//! into the pane's `Term`, and the `OutputSink` the host hands the output to
//! (host.rs), from the thread that reads it off the core's line.
//!
//! The `Term` sits behind alacritty's FairMutex. The parser takes it for at
//! most `PARSE_CHUNK` bytes at a time and lets go between chunks; the window's
//! thread takes it to resize and to copy the viewport out (element.rs), for a
//! frame and, while none is owed, for a wake, to see whether anything on
//! screen changed. So a burst of output costs either a wait of one chunk's
//! parse at most, never the parsing itself. Once it has parsed, the parser
//! wakes the pane, once until the pane has taken the wake: an idle session
//! wakes nothing.
//!
//! Until the session's start has answered, the sink holds what comes. A core
//! that numbers its output (each chunk's text offset) answers with the offset
//! its backlog ends at: the pane parses the backlog, then what was held from
//! that offset on, cut there, and what comes after, nothing twice and nothing
//! missed (`Parser::attach_at`); a chunk that starts past where the backlog
//! ended means output was missed in between, and the pane starts over
//! (`UiMsg::Gap`). From an older core, a reattach drops what was held and
//! parses the backlog in its place (`Parser::attach`).
//!
//! Nothing here grows without bound, whatever the program writes (`Budget`):
//! output held or queued for the parser past `OUTPUT_MAX` bytes, and replies
//! waiting for the window's thread past `REPLIES_MAX`, are dropped, and the
//! pane says so in one line once the parser has caught up. An OSC payload is
//! cut at `OSC_MAX` bytes before the parser buffers it (`OscCap`). A
//! synchronized update (mode 2026) is drawn when it ends, at its deadline as
//! alacritty's own event loop has it, or once it has buffered `SYNC_MAX`
//! bytes, whichever comes first, so an unfinished frame never holds back what
//! comes after it, nor is a long one parsed under one hold of the lock.

use super::colors::TermPalette;
use super::osc_copy::{CopyInput, Permit};
use crate::dto::{BacklogPart, MAX_REATTACHES};
use crate::host::{OutputCharge, OutputSink};
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Bytes parsed per hold of the Term's lock.
pub const PARSE_CHUNK: usize = 4096;

/// Lines kept above the screen. The CLIs spend most of their time on the
/// alternate screen, which keeps none; this is for the stretches on the normal
/// screen (Codex's history, a shell's output), and the core keeps 2 MB more.
pub const SCROLLBACK: usize = 5000;

pub(super) fn note_history(term: &Term<Listener>, truncated: &AtomicBool) {
    if term.history_size() >= SCROLLBACK {
        truncated.store(true, Ordering::Relaxed);
    }
}

/// The most output, in bytes, held or queued for the parser at once: many
/// times what a CLI writes in a second. Past it, output is dropped. The tests
/// reach a smaller one.
pub const OUTPUT_MAX: usize = if cfg!(test) { 1 << 20 } else { 16 << 20 };
const PIECES_MAX: usize = 4096;

/// The most bytes of replies to the program waiting for the window's thread.
pub const REPLIES_MAX: usize = 1 << 20;

/// What a reply that is not text yet (a color, the text area's size) counts
/// against `REPLIES_MAX`.
const REPLY_COST: usize = 64;

/// The longest OSC payload passed to Alacritty. Clipboard writes are
/// bounded separately on the raw live sink.
pub const OSC_MAX: usize = 64 << 10;

/// The most a synchronized update buffers before it is drawn anyway: all of
/// it is parsed under one hold of the lock when it ends.
pub const SYNC_MAX: usize = 256 << 10;

pub type Shared = Arc<FairMutex<Term<Listener>>>;

/// What the parser tells the pane, on its thread.
pub enum UiMsg {
    /// New output parsed: draw.
    Wake,
    Copy(Permit, String),
    /// A reply to the program's query, and what it counts against
    /// `REPLIES_MAX` until the pane has taken it (`Parser::took_reply`).
    Reply(Event, usize, Option<u64>),
    /// The program asked whether the theme is dark or light (`CSI ? 996 n`),
    /// with the same cost and relay as a `Reply`.
    ThemeQuery(usize, Option<u64>),
    /// Output was missed after the backlog of the attach `Parser::hold`
    /// numbered so: what comes is held, not parsed, until the pane starts
    /// over.
    Gap(u64),
}

/// What is held or queued, and what was dropped since the pane last said so.
#[derive(Default)]
struct Budget {
    output: AtomicUsize,
    pieces: AtomicUsize,
    output_dropped: AtomicUsize,
    replies: AtomicUsize,
    replies_dropped: AtomicUsize,
}

impl Budget {
    /// Takes `n` bytes out of `used` if they fit under `max`; else counts
    /// them into `dropped`.
    fn take(used: &AtomicUsize, dropped: &AtomicUsize, n: usize, max: usize) -> bool {
        let fits = used.try_update(Ordering::AcqRel, Ordering::Acquire, |u| (u + n <= max).then_some(u + n)).is_ok();
        if !fits {
            dropped.fetch_add(n, Ordering::AcqRel);
        }
        fits
    }

    fn release(used: &AtomicUsize, n: usize) {
        let _ = used.try_update(Ordering::AcqRel, Ordering::Acquire, |u| Some(u.saturating_sub(n)));
    }

    /// The pane's line about what was dropped since the last one, if anything was.
    fn said(&self) -> Option<String> {
        let output = self.output_dropped.swap(0, Ordering::AcqRel);
        let replies = self.replies_dropped.swap(0, Ordering::AcqRel);
        if output != 0 {
            crate::diagnostics::report("output-dropped", "terminal-parser-budget", output as u64);
        }
        if replies != 0 {
            crate::diagnostics::report("output-dropped", "terminal-reply-budget", replies as u64);
        }
        let mut what = Vec::new();
        if output > 0 {
            what.push(format!("{} KB of output", output.div_ceil(1024)));
        }
        if replies > 0 {
            what.push(format!("{} KB of replies to the program", replies.div_ceil(1024)));
        }
        (!what.is_empty()).then(|| format!("\r\n\x1b[31m[dropped {}: the pane fell behind]\x1b[0m\r\n", what.join(" and ")))
    }
}

/// The Term's events to the pane: only the replies to the program's queries
/// (the title is the core's to read, clipboard writes use the live sink, nothing
/// rings or blinks). While `quiet`, they are dropped: those in a replayed
/// backlog were answered when they were new.
#[derive(Clone)]
pub struct Listener {
    tx: UnboundedSender<UiMsg>,
    quiet: Arc<AtomicBool>,
    budget: Arc<Budget>,
    relay: Arc<AtomicU64>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let cost = match &event {
            Event::PtyWrite(text) => text.len(),
            Event::ColorRequest(..) | Event::TextAreaSizeRequest(_) => REPLY_COST,
            _ => return,
        };
        self.ask(cost, |relay| UiMsg::Reply(event, cost, relay));
    }
}

impl Listener {
    /// A query for the pane to answer, unless it is replayed or too many wait.
    fn ask(&self, cost: usize, query: impl FnOnce(Option<u64>) -> UiMsg) {
        if self.quiet.load(Ordering::Acquire) || !Budget::take(&self.budget.replies, &self.budget.replies_dropped, cost, REPLIES_MAX) {
            return;
        }
        let relay = self.relay.load(Ordering::Acquire);
        let _ = self.tx.unbounded_send(query((relay != 0).then_some(relay)));
    }
}

/// A new Term of `cols` x `rows`, its scrollback `SCROLLBACK` lines, no
/// clipboard access for the program (OSC 52).
fn new_term(listener: Listener, cols: usize, rows: usize) -> Term<Listener> {
    let config = Config { scrolling_history: SCROLLBACK, osc52: Osc52::Disabled, ..Config::default() };
    Term::new(config, &TermSize::new(cols, rows), listener)
}

pub struct Replay {
    pub backlog: Vec<u8>,
    pub modes: String,
    /// Alternate screen active at the start and end, if the core tracks it.
    pub alternate: Option<[bool; 2]>,
    /// End offsets are relative to the retained text by the time it is queued.
    pub parts: Vec<BacklogPart>,
    pub fullscreen: bool,
}

/// Bound the grids a guest can ask us to allocate, and split only at
/// increasing offsets in the text the snapshot actually carries.
pub fn valid_parts(parts: &[BacklogPart], end: u64, text: &str) -> bool {
    let Some(start) = end.checked_sub(text.len() as u64) else { return false };
    let mut previous = start;
    parts.len() <= MAX_REATTACHES + 1
        && parts.last().is_none_or(|part| part.end == end)
        && parts.iter().all(|part| {
            let valid = (2..=1024).contains(&part.cols)
                && (1..=512).contains(&part.rows)
                && (part.end > previous || (parts.len() == 1 && text.is_empty() && part.end == end))
                && part.end <= end
                && text.is_char_boundary((part.end - start) as usize);
            previous = part.end;
            valid
        })
}

/// One piece of work for the parser thread.
enum Job {
    /// Output, parsed with the program's queries answered; its bytes count
    /// against `OUTPUT_MAX` until parsed.
    Live(Vec<u8>, Option<u64>, Option<OutputCharge>, u64),
    Replay(Replay),
    Boundary,
    /// The program's word on theme reports no longer counts (`ThemeMode`): the
    /// next output is another program's, or some of this one's was dropped.
    ForgetTheme,
    /// Tells of the next whole-screen erase in the live output (`Parser::erased`).
    Watch(futures::channel::oneshot::Sender<()>),
    /// Output from before (a backlog) or the pane's own notices: parsed with
    /// no query answered, after any synchronized update the live output left
    /// open is drawn, and with one it leaves open drawn too, still quiet.
    Quiet(Vec<u8>),
    NoticeIfVisible(&'static str, &'static str),
    /// Runs on the parser thread after everything before it, for the pane, a
    /// test or the bench to know where the parse is.
    Mark(Box<dyn FnOnce() + Send>),
}

/// Whether the program wants to be told when the theme changes (mode 2031).
/// `forget` holds from the moment it is called, whatever the output queued
/// before it still says: only what is queued after can turn the mode on.
#[derive(Default)]
struct ThemeMode {
    on: AtomicBool,
    /// `Job::ForgetTheme`s the parser has yet to reach.
    forgetting: AtomicUsize,
}

impl ThemeMode {
    fn on(&self) -> bool {
        self.forgetting.load(Ordering::Acquire) == 0 && self.on.load(Ordering::Acquire)
    }

    fn set(&self, on: bool) {
        self.on.store(on, Ordering::Release);
    }

    /// The parser reached a `Job::ForgetTheme`.
    fn forgot(&self) {
        self.set(false);
        self.forgetting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The pane's end of its parser.
pub struct Parser {
    #[cfg(luna_test)]
    pub(super) signin: super::probe::Source,
    pub term: Shared,
    /// Once the history reaches its cap, the oldest surviving row may be a
    /// continuation even when the history is shorter after a resize.
    pub history_truncated: Arc<AtomicBool>,
    jobs: Sender<Job>,
    sink: Arc<Sink>,
    budget: Arc<Budget>,
    theme_mode: Arc<ThemeMode>,
    /// Set from the pane's thread when it took a wake: the next parse wakes
    /// it again.
    woken: Arc<AtomicBool>,
    /// Told the length of every chunk parsed, under the Term's lock: the
    /// bench's (bench.rs), set by nothing else.
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    on_parsed: OnParsed,
}

type OnParsed = Arc<std::sync::OnceLock<Box<dyn Fn(usize) + Send + Sync>>>;

/// What the host hands the session's output to.
pub struct Sink {
    route: u64,
    state: Mutex<SinkState>,
    budget: Arc<Budget>,
    theme_mode: Arc<ThemeMode>,
    /// The pane's end, told of a gap (`UiMsg::Gap`).
    tx: UnboundedSender<UiMsg>,
}

struct SinkState {
    jobs: Option<Sender<Job>>,
    relay: Option<u64>,
    /// Output held until the start answers, with its offsets; None once it
    /// has.
    held: Option<Vec<Held>>,
    /// The last output dropped while holding: how many chunks were held before
    /// it, and the offset it ended at, if the core said.
    lost: Option<(usize, Option<u64>)>,
    /// The last thing queued is a `Job::ForgetTheme`: another would say
    /// nothing new, and a long stretch of drops must not fill the queue.
    forgotten: bool,
    /// After an attach at an offset (`Parser::attach_at`), until output
    /// reaches past it: where the backlog ended. Output before it is in the
    /// backlog; output that starts after it means some was missed.
    end: Option<u64>,
    /// Counts the holds (`Parser::hold`), for a gap to say which attach it
    /// broke.
    round: u64,
    /// Where the next chunk starts, by the last one's offset: the core sends
    /// its output with none missing and none twice, so a chunk elsewhere is
    /// said in the log.
    next: Option<u64>,
    copy: CopyInput,
}

impl SinkState {
    /// Queues output or a replay, after which the mode can be on again. False
    /// once the pane is gone.
    fn queue(&mut self, job: Job) -> bool {
        self.forgotten = false;
        self.jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok())
    }

    fn forget_theme(&mut self, mode: &ThemeMode) {
        if let Some(jobs) = &self.jobs
            && !std::mem::replace(&mut self.forgotten, true)
        {
            mode.forgetting.fetch_add(1, Ordering::AcqRel);
            if jobs.send(Job::ForgetTheme).is_err() {
                mode.forgot();
            }
        }
    }

    /// Output that ended at offset `after` was dropped. The program may have
    /// turned theme reports off in it, as Claude Code does before an editor
    /// has the terminal, which a report would then be typed into. Not so
    /// where the backlog has the same output.
    fn lose(&mut self, after: Option<u64>, mode: &ThemeMode) {
        self.copy.cancel();
        if let Some(held) = &self.held {
            self.lost = Some((held.len(), after));
        } else if !in_backlog(self.end, after) {
            self.forget_theme(mode);
        }
    }
}

/// Whether output that ended at offset `after` is all in a backlog that ended
/// at `end`.
fn in_backlog(end: Option<u64>, after: Option<u64>) -> bool {
    end.zip(after).is_some_and(|(end, after)| after <= end)
}

/// A chunk of output held, and where its text starts in the session's, if
/// the core said.
struct Held {
    charge: Option<OutputCharge>,
    data: Vec<u8>,
    offset: Option<u64>,
}

/// Where a chunk of `len` bytes at offset `at` stands against a backlog
/// that ended at `end`.
#[derive(Debug, PartialEq, Eq)]
enum Cut {
    /// All of it is in the backlog.
    Before,
    /// It goes on from the backlog's end: from this byte of it.
    From(usize),
    /// It starts past the backlog's end: what came in between was missed.
    Gap,
}

fn cut(end: u64, at: u64, len: usize) -> Cut {
    if at > end {
        Cut::Gap
    } else if at + len as u64 <= end {
        Cut::Before
    } else {
        Cut::From((end - at) as usize)
    }
}

impl OutputSink for Sink {
    fn bytes(&self, data: &[u8], offset: Option<u64>) -> bool {
        self.bytes_at(data, offset, None)
    }

    fn bytes_at(&self, data: &[u8], offset: Option<u64>, relay: Option<u64>) -> bool {
        self.metered(data, offset, relay, None)
    }

    fn dropped(&self, bytes: usize, offset: Option<u64>, relay: Option<u64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.relay == relay && state.jobs.is_some() {
            let after = offset.and_then(|at| at.checked_add(bytes as u64));
            state.lose(after, &self.theme_mode);
            state.next = after;
            // Other panes may have filled the target's allowance while
            // this parser sleeps. Wake it once for the drop notice.
            if self.budget.output_dropped.fetch_add(bytes, Ordering::AcqRel) == 0
                && let Some(jobs) = &state.jobs
            {
                let _ = jobs.send(Job::Mark(Box::new(|| {})));
            }
        }
    }

    fn metered(&self, data: &[u8], offset: Option<u64>, relay: Option<u64>, charge: Option<OutputCharge>) -> bool {
        self.metered_timed(data, offset, relay, charge, None)
    }

    fn metered_timed(
        &self,
        data: &[u8],
        offset: Option<u64>,
        relay: Option<u64>,
        charge: Option<OutputCharge>,
        timing: Option<crate::diagnostics::keys::Arrival>,
    ) -> bool {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.jobs.is_none() {
            return false;
        }
        if s.relay != relay || data.is_empty() {
            return true;
        }
        if let Some(at) = offset {
            if let Some(next) = s.next.filter(|n| *n != at) {
                s.copy.cancel();
                let what = if at > next { "missing" } else { "twice" };
                log::warn!("terminal output: a chunk at {at} where {next} was next, some of it {what}");
            }
            s.next = Some(at + data.len() as u64);
        }
        let after = offset.map(|at| at + data.len() as u64);
        if !Budget::take(&self.budget.output, &self.budget.output_dropped, data.len(), OUTPUT_MAX) {
            s.lose(after, &self.theme_mode);
            return true;
        }
        if self.budget.pieces.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < PIECES_MAX).then_some(n + 1)).is_err() {
            s.lose(after, &self.theme_mode);
            Budget::release(&self.budget.output, data.len());
            self.budget.output_dropped.fetch_add(data.len(), Ordering::AcqRel);
            return true;
        }
        if let Some(held) = s.held.as_mut() {
            held.push(Held { charge, data: data.to_vec(), offset });
            return true;
        }
        let from = match (s.end, offset) {
            (None, _) => 0,
            (Some(_), None) => {
                s.end = None;
                0
            }
            (Some(end), Some(at)) => match cut(end, at, data.len()) {
                Cut::Before => {
                    Budget::release(&self.budget.output, data.len());
                    Budget::release(&self.budget.pieces, 1);
                    return true;
                }
                Cut::From(i) => {
                    s.end = None;
                    Budget::release(&self.budget.output, i);
                    i
                }
                // Nothing more is parsed until the pane starts over.
                Cut::Gap => {
                    s.copy.reset();
                    Budget::release(&self.budget.output, data.len());
                    Budget::release(&self.budget.pieces, 1);
                    s.end = None;
                    s.held = Some(Vec::new());
                    let _ = self.tx.unbounded_send(UiMsg::Gap(s.round));
                    return true;
                }
            },
        };
        let trace = timing.map_or(0, |timing| crate::diagnostics::keys::arrived(self.route, timing));
        if !s.queue(Job::Live(data[from..].to_vec(), relay, charge, trace)) {
            return false;
        }
        // A chunk that straddles the attach point can carry on an escape
        // from the replay. Only its new bytes advance framing, with writes
        // disabled for the whole chunk.
        if from != 0 {
            s.copy.replay(&data[from..]);
        } else if let Some((permit, text)) = s.copy.receive(data, Instant::now()) {
            let _ = self.tx.unbounded_send(UiMsg::Copy(permit, text));
        }
        true
    }
}

impl Parser {
    /// A Term and the thread that parses into it, and the pane's end of the
    /// channel the thread tells it on.
    pub fn start(cols: usize, rows: usize) -> (Parser, UnboundedReceiver<UiMsg>) {
        let (tx, rx) = unbounded();
        let quiet = Arc::new(AtomicBool::new(false));
        let budget = Arc::new(Budget::default());
        let relay = Arc::new(AtomicU64::new(0));
        let listener = Listener { tx: tx.clone(), quiet, budget: budget.clone(), relay };
        let term = Arc::new(FairMutex::new(new_term(listener.clone(), cols, rows)));
        let history_truncated = Arc::new(AtomicBool::new(false));
        let (jobs, work) = channel();
        let woken = Arc::new(AtomicBool::new(false));
        let theme_mode = Arc::new(ThemeMode::default());
        let state = SinkState {
            jobs: Some(jobs.clone()),
            held: None,
            lost: None,
            forgotten: false,
            end: None,
            round: 0,
            next: None,
            relay: None,
            copy: CopyInput::default(),
        };
        static NEXT_ROUTE: AtomicU64 = AtomicU64::new(1);
        let route = NEXT_ROUTE.fetch_add(1, Ordering::Relaxed);
        let sink = Arc::new(Sink { route, state: Mutex::new(state), budget: budget.clone(), theme_mode: theme_mode.clone(), tx });
        #[cfg(luna_test)]
        let signin = super::probe::Source::default();
        let thread = Thread {
            route,
            trace: std::cell::Cell::new(0),
            #[cfg(luna_test)]
            signin: signin.clone(),
            term: term.clone(),
            history_truncated: history_truncated.clone(),
            listener,
            theme: std::cell::RefCell::default(),
            theme_mode: theme_mode.clone(),
            erase: std::cell::RefCell::default(),
            woken: woken.clone(),
            on_parsed: OnParsed::default(),
        };
        let on_parsed = thread.on_parsed.clone();
        let spawned = std::thread::Builder::new().name("luna-term-parser".into()).spawn(move || thread.run(work));
        if let Err(e) = spawned {
            log::error!("the terminal's parser did not start: {e}");
        }
        (
            Parser {
                #[cfg(luna_test)]
                signin,
                term,
                history_truncated,
                jobs,
                sink,
                budget,
                theme_mode,
                woken,
                on_parsed,
            },
            rx,
        )
    }

    /// Tells `f` the length of every chunk parsed from now on (the benches).
    /// The first given stays.
    #[cfg(feature = "shots")]
    pub fn on_parsed(&self, f: impl Fn(usize) + Send + Sync + 'static) {
        let _ = self.on_parsed.set(Box::new(f));
    }

    pub fn sink(&self) -> Arc<Sink> {
        self.sink.clone()
    }

    pub fn route(&self) -> u64 {
        self.sink.route
    }

    pub(super) fn arm_copy(&self) {
        let mut state = self.sink.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.held.is_none() {
            state.copy.arm(Instant::now());
        }
    }

    pub(super) fn cancel_copy(&self) {
        self.sink.state.lock().unwrap_or_else(|e| e.into_inner()).copy.cancel();
    }

    /// The program wants to be told when the theme changes (mode 2031), as of
    /// the last output parsed; not while some dropped since is not accounted
    /// for.
    pub fn reports_theme(&self) -> bool {
        self.theme_mode.on()
    }

    /// The pane took a wake and is about to draw what was parsed.
    pub fn took_wake(&self) {
        self.woken.store(false, Ordering::Release);
    }

    /// The pane took a reply of `cost` (`UiMsg::Reply`).
    pub fn took_reply(&self, cost: usize) {
        Budget::release(&self.budget.replies, cost);
    }

    /// Holds the output that comes from now until `attach` or `attach_at`,
    /// and drops any held for a start that was never answered (its core
    /// went away): the attach's number.
    pub fn hold_at(&self, relay: Option<u64>) -> u64 {
        let mut s = self.sink.state.lock().unwrap_or_else(|e| e.into_inner());
        s.copy.reset();
        if s.relay != relay {
            crate::diagnostics::keys::detach(self.route(), "pane-restarted");
            let _ = self.jobs.send(Job::Boundary);
            s.relay = relay;
        }
        // What starts now may be another program, which has asked for nothing;
        // a session that runs on brings its modes with its backlog.
        s.forget_theme(&self.theme_mode);
        s.lost = None;
        if let Some(held) = s.held.replace(Vec::new()) {
            Budget::release(&self.budget.output, held.iter().map(|h| h.data.len()).sum());
            Budget::release(&self.budget.pieces, held.len());
        }
        s.end = None;
        s.next = None;
        s.round += 1;
        s.round
    }

    /// The session's start answered with a backlog that ends at text offset
    /// `end`: `before` is parsed first, quiet (the backlog, with no query in
    /// it answered again, and what the pane puts after it), then `live` (the
    /// backlog's last escape, left unfinished, so the rest of it finds it
    /// whole), then what was held from `end` on, cut there, and everything
    /// after. False, with nothing parsed and output still held, when what
    /// was held starts past `end`: some was missed, and the pane starts over.
    pub fn attach_at(&self, before: Option<Replay>, live: Vec<u8>, end: u64) -> bool {
        let mut s = self.sink.state.lock().unwrap_or_else(|e| e.into_inner());
        let held = s.held.take().unwrap_or_default();
        // Dropped output the backlog has as well is not lost.
        let lost = s.lost.take().filter(|(_, after)| !in_backlog(Some(end), *after)).map(|(at, _)| at);
        let pieces = held.len();
        let total: usize = held.iter().map(|h| h.data.len()).sum();
        let (mut kept, mut dropped, mut boundary) = (Vec::new(), 0, Some(end));
        for (i, Held { mut data, offset, charge }) in held.into_iter().enumerate() {
            let after_loss = lost.is_some_and(|at| i >= at);
            match (boundary, offset) {
                (None, _) => kept.push((data, charge, after_loss)),
                (Some(_), None) => {
                    boundary = None;
                    kept.push((data, charge, after_loss));
                }
                (Some(end), Some(at)) => match cut(end, at, data.len()) {
                    Cut::Before => dropped += data.len(),
                    Cut::From(i) => {
                        boundary = None;
                        dropped += i;
                        data.drain(..i);
                        kept.push((data, charge, after_loss));
                    }
                    Cut::Gap => {
                        Budget::release(&self.budget.output, total);
                        Budget::release(&self.budget.pieces, pieces);
                        s.held = Some(Vec::new());
                        return false;
                    }
                },
            }
        }
        Budget::release(&self.budget.output, dropped);
        Budget::release(&self.budget.pieces, pieces - kept.len());
        log::debug!("terminal attached at {end}: {dropped} bytes held were in the backlog, {} chunks go after it", kept.len());
        s.end = boundary;
        if let Some(replay) = before {
            s.copy.replay(&replay.backlog);
            s.queue(Job::Replay(replay));
        }
        if !live.is_empty() {
            s.copy.replay(&live);
            self.budget.output.fetch_add(live.len(), Ordering::AcqRel);
            self.budget.pieces.fetch_add(1, Ordering::AcqRel);
            let relay = s.relay;
            s.queue(Job::Live(live, relay, None, 0));
        }
        let mut lost = lost.is_some();
        for (chunk, charge, after_loss) in kept {
            if after_loss && std::mem::take(&mut lost) {
                s.forget_theme(&self.theme_mode);
            }
            s.copy.replay(&chunk);
            let relay = s.relay;
            s.queue(Job::Live(chunk, relay, charge, 0));
        }
        if lost {
            s.forget_theme(&self.theme_mode);
        }
        true
    }

    /// The session's start answered: `before` is parsed first (a backlog,
    /// with no query in it answered again, and what the pane puts after it),
    /// then, if `keep_held`, whatever came in since `hold`, live, then
    /// everything after. A reattach does not keep it: some of it was sent
    /// before the backlog was taken, and is in it already, and the modes the
    /// pane puts back after the backlog may be newer than the rest; the CLI
    /// paints its screen again after (mod.rs `nudge_repaint`).
    pub fn attach(&self, before: Vec<u8>, keep_held: bool) {
        self.attach_legacy((!before.is_empty()).then_some(Job::Quiet(before)), keep_held);
    }

    pub fn replay(&self, replay: Replay) {
        crate::diagnostics::report("output-replayed", "legacy-terminal-attach", replay.backlog.len() as u64);
        self.attach_legacy(Some(Job::Replay(replay)), false);
    }

    fn attach_legacy(&self, before: Option<Job>, keep_held: bool) {
        let mut s = self.sink.state.lock().unwrap_or_else(|e| e.into_inner());
        let held = s.held.take().unwrap_or_default();
        let mut lost = s.lost.take().map(|(at, _)| at);
        if let Some(job) = before {
            match &job {
                Job::Quiet(bytes) => s.copy.replay(bytes),
                Job::Replay(replay) => s.copy.replay(&replay.backlog),
                _ => {}
            }
            s.queue(job);
        }
        if keep_held {
            for (i, chunk) in held.into_iter().enumerate() {
                if lost.take_if(|at| i >= *at).is_some() {
                    s.forget_theme(&self.theme_mode);
                }
                s.copy.replay(&chunk.data);
                let relay = s.relay;
                s.queue(Job::Live(chunk.data, relay, chunk.charge, 0));
            }
        } else {
            Budget::release(&self.budget.output, held.iter().map(|h| h.data.len()).sum());
            Budget::release(&self.budget.pieces, held.len());
        }
        if lost.is_some() {
            s.forget_theme(&self.theme_mode);
        }
    }

    /// Resolves once everything sent to the parser so far is parsed.
    pub fn parsed(&self) -> futures::channel::oneshot::Receiver<()> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = self.jobs.send(Job::Mark(Box::new(move || {
            let _ = tx.send(());
        })));
        rx
    }

    /// Resolves once the program erases its whole screen (`EraseScan`) in
    /// output that comes from now on. The last one asked is the one told.
    pub fn erased(&self) -> futures::channel::oneshot::Receiver<()> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = self.jobs.send(Job::Watch(tx));
        rx
    }

    /// Text of the pane's own, parsed after what came before it: a notice
    /// in the session's output, never answered.
    pub fn notice(&self, text: &str) {
        let _ = self.jobs.send(Job::Quiet(text.as_bytes().to_vec()));
    }

    /// Check here in the queue so even the last output before exit has been parsed.
    pub fn notice_if_visible(&self, message: &'static str, notice: &'static str) {
        let _ = self.jobs.send(Job::NoticeIfVisible(message, notice));
    }

    /// Output as if the session had written it (tests).
    #[cfg(test)]
    pub fn feed(&self, bytes: &[u8]) {
        self.budget.output.fetch_add(bytes.len(), Ordering::AcqRel);
        self.budget.pieces.fetch_add(1, Ordering::AcqRel);
        let _ = self.jobs.send(Job::Live(bytes.to_vec(), None, None, 0));
    }

    /// Calls `f` on the parser thread once everything sent before is parsed.
    #[cfg(any(test, feature = "shots", luna_test))]
    pub fn mark(&self, f: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Job::Mark(Box::new(f)));
    }

    /// Blocks until everything sent so far is parsed (tests, the shots).
    #[cfg(any(test, feature = "shots"))]
    pub fn settle(&self) {
        let (tx, rx) = channel();
        self.mark(move || {
            let _ = tx.send(());
        });
        let _ = rx.recv();
    }
}

impl Drop for Parser {
    /// The pane is gone, and has taken its route back (mod.rs): a chunk
    /// already on its way is refused, and the thread ends once the last
    /// sender has.
    fn drop(&mut self) {
        crate::diagnostics::keys::detach(self.route(), "pane-gone");
        let mut s = self.sink.state.lock().unwrap_or_else(|e| e.into_inner());
        s.jobs = None;
        s.held = None;
        s.copy.reset();
    }
}

/// The parser thread's own.
struct Thread {
    route: u64,
    trace: std::cell::Cell<u64>,
    #[cfg(luna_test)]
    signin: super::probe::Source,
    listener: Listener,
    theme: std::cell::RefCell<ThemeScan>,
    theme_mode: Arc<ThemeMode>,
    /// Whom to tell of the next whole-screen erase, while someone waits.
    erase: std::cell::RefCell<Option<(EraseScan, futures::channel::oneshot::Sender<()>)>>,
    term: Shared,
    history_truncated: Arc<AtomicBool>,
    woken: Arc<AtomicBool>,
    on_parsed: OnParsed,
}

impl Thread {
    fn run(self, work: Receiver<Job>) {
        let mut parser: Processor = Processor::new();
        let mut osc = OscCap::default();
        loop {
            // A synchronized update past its deadline is drawn as it is,
            // however busy the session keeps the parser.
            if parser.sync_timeout().sync_timeout().is_some_and(|d| Instant::now() >= d) {
                self.end_sync(&mut parser);
                if !self.wake() {
                    return;
                }
            }
            let job = match work.try_recv() {
                Ok(job) => job,
                Err(TryRecvError::Disconnected) => return,
                // Caught up: what was dropped is said, and the parser waits,
                // until the open synchronized update's deadline at most.
                Err(TryRecvError::Empty) => match (self.listener.budget.said(), parser.sync_timeout().sync_timeout()) {
                    (Some(said), _) => Job::Quiet(said.into_bytes()),
                    (None, Some(deadline)) => match work.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(job) => job,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return,
                    },
                    (None, None) => match work.recv() {
                        Ok(job) => job,
                        Err(_) => return,
                    },
                },
            };
            #[cfg(luna_test)]
            match &job {
                Job::Boundary => self.signin.replace(&[]),
                Job::Replay(replay) => self.signin.replace(&replay.backlog),
                Job::Live(bytes, ..) => self.signin.append(bytes),
                _ => {}
            }
            let woke = match job {
                Job::Live(b, relay, _charge, trace) => {
                    if trace != 0 {
                        self.trace.set(trace);
                    }
                    Budget::release(&self.listener.budget.output, b.len());
                    Budget::release(&self.listener.budget.pieces, 1);
                    self.listener.relay.store(relay.unwrap_or(0), Ordering::Release);
                    !self.parse(&mut parser, &mut osc, &b, false) || self.wake()
                }
                Job::Boundary => {
                    self.end_sync_as(&mut parser, true);
                    parser = Processor::new();
                    osc = OscCap::default();
                    self.theme.take();
                    true
                }
                Job::ForgetTheme => {
                    self.theme.take();
                    self.theme_mode.forgot();
                    true
                }
                Job::Watch(told) => {
                    self.erase.replace(Some((EraseScan::default(), told)));
                    true
                }
                Job::Quiet(b) => self.quiet(&mut parser, &mut osc, &b),
                Job::NoticeIfVisible(message, notice) => {
                    self.end_sync(&mut parser);
                    let visible = {
                        let term = self.term.lock();
                        let end = Point::new(term.bottommost_line(), term.last_column());
                        term.bounds_to_string(Point::new(Line(0), Column(0)), end).contains(message)
                    };
                    !visible || self.quiet(&mut parser, &mut osc, notice.as_bytes())
                }
                Job::Replay(replay) => {
                    self.end_sync_as(&mut parser, true);
                    parser = Processor::new();
                    osc = OscCap::default();
                    self.replay(replay)
                }
                // Whoever waits for the parse to get here sees what was
                // dropped before it said too.
                Job::Mark(f) => {
                    let woke = match self.listener.budget.said() {
                        Some(said) => self.quiet(&mut parser, &mut osc, said.as_bytes()),
                        None => true,
                    };
                    f();
                    woke
                }
            };
            if !woke {
                return;
            }
        }
    }

    /// Parse off screen so a draw between chunks never shows the old viewport.
    fn replay(&self, Replay { backlog, modes, alternate, parts, fullscreen }: Replay) -> bool {
        let mut term = if let Some(first) = parts.first() {
            new_term(self.listener.clone(), first.cols.into(), first.rows.into())
        } else {
            let current = self.term.lock();
            new_term(self.listener.clone(), current.columns(), current.screen_lines())
        };
        let first_switch = alternate.is_none().then(|| first_screen_switch(&backlog)).flatten();
        if matches!(alternate, Some([true, _])) || first_switch == Some(false) {
            term.swap_alt();
        }
        self.listener.quiet.store(true, Ordering::Release);
        // The modes that follow say it too, except from a core too old to
        // keep this one: then the backlog's last word on it stands, if any.
        self.theme_mode.set(false);
        let mut theme = ThemeScan::default();
        for &b in &backlog {
            self.theme_word(theme.step(b));
        }
        self.theme.take();
        let truncated = AtomicBool::new(false);
        let mut start = 0;
        // A previous pane blanked the viewport before live output resumed.
        // Without that cut an ED 2 repaint saves the old screen as history.
        for pair in parts.windows(2) {
            let end = backlog.len().min(pair[0].end as usize);
            let cut = start + unfinished_escape(&backlog[start..end]);
            replay_bytes(&mut term, &backlog[start..cut], &truncated);
            let next = pair[1];
            term = self.reset_viewport(term, next.cols.into(), next.rows.into(), None, &truncated);
            start = cut;
        }
        replay_bytes(&mut term, &backlog[start..], &truncated);
        // An older core can trim the entry to Claude's fullscreen UI.
        // Its repaints would be mistaken for thousands of primary rows.
        if fullscreen && alternate.is_none() && first_switch.is_none() {
            term.grid_mut().clear_history();
            truncated.store(false, Ordering::Relaxed);
        }
        let mut current = self.term.lock();
        *current = self.reset_viewport(term, current.columns(), current.screen_lines(), alternate.map(|a| a[1]), &truncated);
        self.history_truncated.store(truncated.into_inner(), Ordering::Relaxed);
        drop(current);
        self.listener.quiet.store(false, Ordering::Release);
        // A legacy backlog can end inside a control string. Restore modes
        // with a fresh parser so that string cannot swallow them.
        self.quiet(&mut Processor::new(), &mut OscCap::default(), modes.as_bytes())
    }

    fn reset_viewport(
        &self,
        mut term: Term<Listener>,
        cols: usize,
        rows: usize,
        alternate: Option<bool>,
        truncated: &AtomicBool,
    ) -> Term<Listener> {
        let observed = term.mode().contains(TermMode::ALT_SCREEN);
        if observed {
            term.swap_alt();
        }
        // Cut at the source size, before a resize can mix history and
        // the viewport. RIS would discard history and ED 2 would add to it.
        term.scroll_display(Scroll::Bottom);
        let grid = term.grid_mut();
        grid.cursor = Default::default();
        grid.saved_cursor = Default::default();
        grid.reset_region(..);
        if grid.history_size() > 0 {
            let last = Column(grid.columns() - 1);
            grid[Line(-1)][last].flags.remove(Flags::WRAPLINE | Flags::LEADING_WIDE_CHAR_SPACER);
        }
        // Growing vertically pulls history into the top of the blank
        // viewport. Put those rows back before reflowing the width.
        let pulled = rows.saturating_sub(grid.screen_lines()).min(grid.history_size());
        grid.resize(true, rows, grid.columns());
        if pulled > 0 {
            grid.scroll_up(&(Line(0)..Line(rows as i32)), pulled);
            grid.cursor = Default::default();
            grid.saved_cursor = Default::default();
        }
        grid.resize(true, rows, cols);
        let mut clean = new_term(self.listener.clone(), cols, rows);
        std::mem::swap(grid, clean.grid_mut());
        note_history(&clean, truncated);
        if alternate.unwrap_or(observed) {
            clean.swap_alt();
        }
        clean
    }

    /// Parses a notice: after what the live output left in a
    /// synchronized update is drawn, as live, and with any it leaves open
    /// drawn too, still quiet, before any live byte. False once the pane is
    /// gone.
    fn quiet(&self, parser: &mut Processor, osc: &mut OscCap, bytes: &[u8]) -> bool {
        self.end_sync(parser);
        self.parse(parser, osc, bytes, true);
        self.end_sync_as(parser, true);
        self.wake()
    }

    /// Parses `bytes`, `PARSE_CHUNK` at a time, each under its own hold of
    /// the lock; true when some of it was not buffered by a synchronized
    /// update, and so is there to draw.
    fn parse(&self, parser: &mut Processor, osc: &mut OscCap, bytes: &[u8], quiet: bool) -> bool {
        self.listener.quiet.store(quiet, Ordering::Release);
        let mut shown = false;
        for piece in bytes.chunks(PARSE_CHUNK) {
            let piece = osc.cap(piece);
            let before = parser.sync_bytes_count();
            let mut t = self.term.lock();
            // Up to a theme query first, so its answer keeps its place among
            // the others: programs end a batch of queries with one that every
            // terminal answers. Not inside a synchronized update (2026): the
            // others wait there until it is drawn, and this one, like a turn
            // of mode 2031, is taken as it is read.
            let mut from = 0;
            let mut theme = self.theme.borrow_mut();
            for (i, &b) in piece.iter().enumerate() {
                if self.theme_word(theme.step(b)) {
                    advance(parser, &mut t, &piece[from..=i]);
                    from = i + 1;
                    self.listener.ask(REPLY_COST, |relay| UiMsg::ThemeQuery(REPLY_COST, relay));
                }
            }
            drop(theme);
            advance(parser, &mut t, &piece[from..]);
            note_history(&t, &self.history_truncated);
            let visible = parser.sync_bytes_count() < before + piece.len();
            if visible && parser.sync_bytes_count() == 0 {
                crate::diagnostics::keys::parsed(self.route, self.trace.take());
            }
            drop(t);
            let mut erase = self.erase.borrow_mut();
            erase.take_if(|(_, told)| told.is_canceled());
            if !quiet && let Some((_, told)) = erase.take_if(|(scan, _)| piece.iter().any(|&b| scan.step(b))) {
                let _ = told.send(());
            }
            drop(erase);
            shown |= visible;
            if let Some(f) = self.on_parsed.get() {
                f(piece.len());
            }
        }
        self.listener.quiet.store(false, Ordering::Release);
        shown
    }

    /// Keeps what the program said of the theme; true for a query.
    fn theme_word(&self, word: Option<ThemeWord>) -> bool {
        match word {
            Some(ThemeWord::Reports(on)) => self.theme_mode.set(on),
            Some(ThemeWord::Query) => return true,
            None => {}
        }
        false
    }

    /// Draws an open synchronized update now.
    fn end_sync(&self, parser: &mut Processor) {
        self.end_sync_as(parser, false);
    }

    fn end_sync_as(&self, parser: &mut Processor, quiet: bool) {
        if parser.sync_timeout().sync_timeout().is_none() {
            return;
        }
        self.listener.quiet.store(quiet, Ordering::Release);
        {
            let mut t = self.term.lock();
            parser.stop_sync(&mut *t);
            note_history(&t, &self.history_truncated);
            crate::diagnostics::keys::parsed(self.route, self.trace.take());
        }
        self.listener.quiet.store(false, Ordering::Release);
    }

    /// Wakes the pane, once until it has taken the wake: whatever is parsed
    /// meanwhile is drawn by the same frame. False once the pane is gone.
    fn wake(&self) -> bool {
        self.woken.swap(true, Ordering::AcqRel) || self.listener.tx.unbounded_send(UiMsg::Wake).is_ok()
    }
}

fn replay_bytes(term: &mut Term<Listener>, bytes: &[u8], truncated: &AtomicBool) {
    let mut parser: Processor = Processor::new();
    let mut osc = OscCap::default();
    for piece in bytes.chunks(PARSE_CHUNK) {
        advance(&mut parser, term, &osc.cap(piece));
        note_history(term, truncated);
    }
    if parser.sync_timeout().sync_timeout().is_some() {
        parser.stop_sync(term);
        note_history(term, truncated);
    }
}

/// For older cores an exit as the first switch implies a trimmed entry.
fn first_screen_switch(bytes: &[u8]) -> Option<bool> {
    bytes.split(|&b| b == 0x1b).skip(1).find_map(|escape| {
        let params = escape.strip_prefix(b"[?")?;
        let end = params.iter().position(|b| (0x40..=0x7e).contains(b))?;
        (matches!(params[end], b'h' | b'l') && params[..end].split(|&b| b == b';').any(|p| p == b"1049")).then_some(params[end] == b'h')
    })
}

fn advance(parser: &mut Processor, term: &mut Term<Listener>, bytes: &[u8]) {
    parser.advance(term, bytes);
    if parser.sync_bytes_count() >= SYNC_MAX {
        parser.stop_sync(term);
    }
}

/// Cuts every OSC payload (ESC ] ... BEL or ST) to `OSC_MAX` bytes before the
/// parser sees it: vte keeps a payload whole until it ends, and a program
/// could make one as long as it liked. Kept across chunks; the terminator
/// always goes through, so the sequence still ends where it did.
#[derive(Default)]
pub(super) struct OscCap {
    state: OscState,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum OscState {
    #[default]
    Ground,
    Esc,
    /// Inside a payload, this many bytes of it passed on.
    Osc(usize),
}

impl OscCap {
    pub(super) fn cap<'a>(&mut self, input: &'a [u8]) -> Cow<'a, [u8]> {
        let mut out: Option<Vec<u8>> = None;
        for (i, &b) in input.iter().enumerate() {
            let keep = self.step(b);
            match (&mut out, keep) {
                (Some(o), true) => o.push(b),
                (None, false) => out = Some(input[..i].to_vec()),
                _ => {}
            }
        }
        out.map_or(Cow::Borrowed(input), Cow::Owned)
    }

    /// Takes one byte; false when it is dropped.
    fn step(&mut self, b: u8) -> bool {
        self.state = match (self.state, b) {
            (_, 0x1b) => OscState::Esc,
            (OscState::Esc, b']') => OscState::Osc(0),
            (OscState::Osc(_), 0x07 | 0x18 | 0x1a) => OscState::Ground,
            (OscState::Osc(n), _) if n >= OSC_MAX => return false,
            (OscState::Osc(n), _) => OscState::Osc(n + 1),
            (OscState::Esc | OscState::Ground, _) => OscState::Ground,
        };
        true
    }
}

/// What a program says about the theme, which alacritty_terminal does not know:
/// whether to report its changes (`CSI ? 2031 h` and `l`; a full reset turns
/// that off) and the query for it (`CSI ? 996 n`).
#[derive(Debug, PartialEq, Eq)]
enum ThemeWord {
    Reports(bool),
    Query,
}

/// Finds `ThemeWord`s in the output, byte by byte, split anywhere.
#[derive(Default)]
struct ThemeScan {
    state: ThemeState,
    params: Vec<u8>,
}

#[derive(Default, Clone, Copy)]
enum ThemeState {
    #[default]
    Ground,
    Esc,
    Csi,
    /// In the parameters of `CSI ?`.
    Private,
}

impl ThemeScan {
    /// Longer parameters than any program sends: the sequence is passed over.
    const PARAMS_MAX: usize = 64;

    fn step(&mut self, b: u8) -> Option<ThemeWord> {
        let (state, word) = match (self.state, b) {
            (_, 0x1b) => (ThemeState::Esc, None),
            (ThemeState::Esc, b'[') => (ThemeState::Csi, None),
            (ThemeState::Esc, b'c') => (ThemeState::Ground, Some(ThemeWord::Reports(false))),
            (ThemeState::Csi, b'?') => {
                self.params.clear();
                (ThemeState::Private, None)
            }
            (ThemeState::Private, b'0'..=b'9' | b';') if self.params.len() < Self::PARAMS_MAX => {
                self.params.push(b);
                (ThemeState::Private, None)
            }
            (ThemeState::Private, b'h' | b'l') if self.params.split(|&c| c == b';').any(|p| p == b"2031") => {
                (ThemeState::Ground, Some(ThemeWord::Reports(b == b'h')))
            }
            (ThemeState::Private, b'n') if self.params == b"996" => (ThemeState::Ground, Some(ThemeWord::Query)),
            _ => (ThemeState::Ground, None),
        };
        self.state = state;
        word
    }
}

/// Finds an erase of the whole screen in the output, byte by byte, split
/// anywhere: ED 2 (Claude Code fullscreen, Codex drawing inline), or right
/// after the cursor went home, ED 0 (Codex on the alternate screen) or EL 2,
/// which goes on row by row (Claude Code drawing inline, its trust dialog
/// always). Every repaint for a new size seen of either began with one of
/// these (docs/cli-compatibility.md, 2.1.357 and 0.180.0).
#[derive(Default)]
struct EraseScan {
    state: EraseState,
    params: Vec<u8>,
    /// The last thing in the output was the cursor going home.
    home: bool,
}

#[derive(Default, Clone, Copy)]
enum EraseState {
    #[default]
    Ground,
    Esc,
    Csi,
}

impl EraseScan {
    fn step(&mut self, b: u8) -> bool {
        let (state, home, erased) = match (self.state, b) {
            (_, 0x1b) => (EraseState::Esc, self.home, false),
            (EraseState::Esc, b'[') => {
                self.params.clear();
                (EraseState::Csi, self.home, false)
            }
            (EraseState::Csi, b'0'..=b'9' | b';') if self.params.len() < 8 => {
                self.params.push(b);
                (EraseState::Csi, self.home, false)
            }
            (EraseState::Csi, b'H') => (EraseState::Ground, matches!(&self.params[..], b"" | b"1" | b"1;1"), false),
            (EraseState::Csi, b'J') => {
                let whole = self.params == b"2" || (self.home && matches!(&self.params[..], b"" | b"0"));
                (EraseState::Ground, false, whole)
            }
            (EraseState::Csi, b'K') => (EraseState::Ground, false, self.home && self.params == b"2"),
            _ => (EraseState::Ground, false, false),
        };
        (self.state, self.home) = (state, home);
        erased
    }
}

/// Where an escape sequence that `bytes` leaves unfinished starts (its ESC),
/// or `bytes.len()` when every one is finished: a backlog taken between two
/// reads of the CLI's output can end inside one, whose rest then comes in the
/// next chunk. Unfinished: a lone ESC, a CSI with no final byte yet, an OSC
/// with no BEL yet, a DCS, SOS, PM or APC (each ended only by ST, whose ESC
/// would be the last), and ESC with intermediates and no final byte. CAN and
/// SUB cancel one.
pub fn unfinished_escape(bytes: &[u8]) -> usize {
    let Some(i) = bytes.iter().rposition(|&b| b == 0x1b) else { return bytes.len() };
    let rest = &bytes[i + 1..];
    if rest.iter().any(|&b| matches!(b, 0x18 | 0x1a)) {
        return bytes.len();
    }
    let finished = match rest.first() {
        None => false,
        Some(b'[') => rest[1..].iter().any(|b| (0x40..=0x7e).contains(b)),
        Some(b']') => rest.contains(&0x07),
        Some(b'P' | b'X' | b'^' | b'_') => false,
        Some(0x20..=0x2f) => rest[1..].iter().any(|b| (0x30..=0x7e).contains(b)),
        Some(_) => true,
    };
    if finished { bytes.len() } else { i }
}

/// The colors a program's color query (OSC 4/10/11) is answered with.
pub fn answer_color(palette: &TermPalette, term: &Shared, index: usize) -> alacritty_terminal::vte::ansi::Rgb {
    palette.answer(index, term.lock().colors())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_screen_erase_is_taken_for_a_repaint_across_any_split() {
        let erases = |bytes: &[u8]| {
            let mut scan = EraseScan::default();
            bytes.iter().filter(|&&b| scan.step(b)).count()
        };
        // As each CLI begins a repaint for a new size.
        assert_eq!(erases(b"\x1b[?1000h\x1b[?1006h\x1b[2J\x1b[H\r\x1b[1B"), 1);
        assert_eq!(erases(b"\x1b[?2026h\x1b[1;1H\x1b[J\x1b[?25l"), 1);
        assert_eq!(erases(b"\x1b[r\x1b[0m\x1b[H\x1b[2J\x1b[3J\x1b[H"), 1);
        assert_eq!(erases(b"\x1b[4B\x1b[H\x1b[2K\x1b[1B\x1b[2K\x1b[1B\x1b[2K\x1b[H\r\r\n"), 1);
        // Part of the screen, the scrollback, or text in between.
        for part in [
            "\x1b[J",
            "\x1b[5;1H\x1b[J",
            "\x1b[1;1Hx\x1b[J",
            "\x1b[H\x1b[K",
            "\x1b[5;1H\x1b[2K",
            "\x1b[H\x1b[1J",
            "\x1b[3J",
            "\x1b[12J",
            "[2J",
            "\x1b[?2J",
        ] {
            assert_eq!(erases(part.as_bytes()), 0, "{part:?}");
        }
    }

    #[test]
    fn theme_words_are_found_across_any_split_and_nowhere_else() {
        let words = |bytes: &[u8]| {
            let mut scan = ThemeScan::default();
            bytes.iter().filter_map(|&b| scan.step(b)).collect::<Vec<_>>()
        };
        use ThemeWord::{Query, Reports};
        assert_eq!(words(b"a\x1b[?2031hb\x1b[?996n\x1b[?1004;2031l"), [Reports(true), Query, Reports(false)]);
        assert_eq!(words(b"\x1b[?2031h\x1bc"), [Reports(true), Reports(false)]);
        // A sequence begun again, and one of many parameters passed over.
        assert_eq!(words(b"\x1b[?20\x1b[?2031h"), [Reports(true)]);
        assert_eq!(words(&[b"\x1b[?", "1;".repeat(80).as_bytes(), b"2031h"].concat()), []);
        for no in ["[?2031h", "\x1b[2031h", "\x1b[996n", "\x1b[?2031$p", "\x1b[?20310h", "\x1b[?997;1n", "\x1b]0;?2031h\x07"] {
            assert_eq!(words(no.as_bytes()), [], "{no:?}");
        }
    }

    /// A parser stopped on a job until told to go on, so output queues behind.
    fn stopped() -> (Parser, UnboundedReceiver<UiMsg>, Sender<()>) {
        let (parser, messages) = Parser::start(80, 24);
        let (go, gate) = channel::<()>();
        let (held, holding) = channel();
        parser.mark(move || {
            let _ = held.send(());
            let _ = gate.recv();
        });
        holding.recv().unwrap();
        (parser, messages, go)
    }

    const ON: &[u8] = b"\x1b[?2031h";

    /// A dropped piece may have turned the mode off: it is off from the drop
    /// on, though output from before it is yet to be parsed, and on again only
    /// by output after it. Whoever dropped it.
    #[test]
    fn dropped_output_turns_theme_reports_off_until_the_program_asks_again() {
        let big = vec![b'x'; OUTPUT_MAX];
        type Lose = fn(&Sink, &[u8]);
        let ways: [Lose; 3] = [
            |sink, big| assert!(sink.bytes(big, None)),
            |sink, _| sink.dropped(8, None, None),
            |sink, _| (0..PIECES_MAX).for_each(|_| assert!(sink.bytes(b"x", None))),
        ];
        for (n, lose) in ways.into_iter().enumerate() {
            let (parser, _messages, go) = stopped();
            let sink = parser.sink();
            assert!(sink.bytes(ON, None));
            lose(&sink, &big);
            assert!(!parser.reports_theme());
            go.send(()).unwrap();
            parser.settle();
            assert!(!parser.reports_theme(), "way {n}: the queued one is from before the drop");
            assert!(sink.bytes(ON, None));
            parser.settle();
            assert!(parser.reports_theme(), "way {n}: asked again");
            sink.dropped(8, None, None);
            assert!(!parser.reports_theme(), "way {n}: at once");
        }
        // One asked for right behind the drop, both still queued.
        let (parser, _messages, go) = stopped();
        let sink = parser.sink();
        sink.dropped(8, None, None);
        assert!(sink.bytes(ON, None));
        go.send(()).unwrap();
        parser.settle();
        assert!(parser.reports_theme());
    }

    #[test]
    fn a_stretch_of_drops_queues_one_theme_job() {
        let (parser, _messages, go) = stopped();
        let sink = parser.sink();
        for _ in 0..100 {
            sink.dropped(8, None, None);
        }
        assert_eq!(parser.theme_mode.forgetting.load(Ordering::Acquire), 1);
        go.send(()).unwrap();
        parser.settle();
        assert_eq!(parser.theme_mode.forgetting.load(Ordering::Acquire), 0);
    }

    /// Output dropped while the start is awaited counts from its place among
    /// what was held; where the backlog has it too, nothing was lost.
    #[test]
    fn output_dropped_while_held_turns_theme_reports_off_in_its_place() {
        // Held from offset 10 on: one chunk, a drop of 5 bytes, one chunk more.
        let attach = |first: &[u8], then: &[u8], end: u64, exact: bool| {
            let (parser, _messages) = Parser::start(80, 24);
            let sink = parser.sink();
            parser.hold_at(None);
            let at = 10 + first.len() as u64;
            assert!(sink.bytes(first, Some(10)));
            sink.dropped(5, Some(at), None);
            if !then.is_empty() {
                assert!(sink.bytes(then, Some(at + 5)));
            }
            if exact {
                let replay = Replay {
                    backlog: b"old".to_vec(),
                    modes: String::from_utf8(ON.to_vec()).unwrap(),
                    alternate: None,
                    parts: Vec::new(),
                    fullscreen: false,
                };
                assert!(parser.attach_at(Some(replay), Vec::new(), end));
            } else {
                parser.attach(Vec::new(), true);
            }
            parser.settle();
            parser.reports_theme()
        };
        for exact in [true, false] {
            assert!(!attach(ON, b"after", 10, exact), "on before the drop, exact {exact}");
            assert!(!attach(ON, b"", 10, exact), "nothing after the drop, exact {exact}");
            assert!(attach(b"before", ON, 10, exact), "on after the drop, exact {exact}");
        }
        assert!(attach(b"before", b"after", 21, true), "the backlog has the dropped output, and its modes stand");
        assert!(!attach(b"before", b"", 20, true), "its last byte is not in the backlog");
    }

    /// Each start begins with nothing asked for, with no word of it in the
    /// output or the pane's notices.
    #[test]
    fn a_new_start_forgets_what_the_program_before_asked() {
        let (parser, _messages) = Parser::start(80, 24);
        let sink = parser.sink();
        assert!(sink.bytes(ON, None));
        parser.settle();
        assert!(parser.reports_theme());
        parser.hold_at(None);
        assert!(!parser.reports_theme());
        assert!(parser.attach_at(None, Vec::new(), 0));
        parser.settle();
        assert!(!parser.reports_theme());
        assert!(sink.bytes(ON, Some(0)));
        parser.settle();
        assert!(parser.reports_theme());
    }

    #[test]
    fn osc_copy_never_scans_held_output_or_a_sequence_started_before_the_gesture() {
        let (parser, mut messages) = Parser::start(80, 24);
        let sink = parser.sink();
        let offer = b"\x1b]52;c;eA==\x07";
        parser.hold_at(None);
        parser.arm_copy();
        assert!(sink.bytes(offer, Some(0)));
        assert!(parser.attach_at(None, Vec::new(), 0));
        assert!(sink.bytes(b"\x1b]52;c;", Some(offer.len() as u64)));
        parser.arm_copy();
        assert!(sink.bytes(b"eA==\x07", Some(offer.len() as u64 + 7)));
        parser.settle();
        while let Ok(message) = messages.try_recv() {
            assert!(!matches!(message, UiMsg::Copy(..)));
        }
        parser.arm_copy();
        assert!(sink.bytes(offer, Some(offer.len() as u64 + 12)));
        assert!(std::iter::from_fn(|| messages.try_recv().ok()).any(|msg| matches!(msg, UiMsg::Copy(_, text) if text == "x")));
    }

    #[test]
    fn osc_copy_an_open_replayed_osc_blocks_offers_until_its_terminator() {
        let (parser, mut messages) = Parser::start(80, 24);
        let sink = parser.sink();
        let mut backlog = b"before\x1b]0;title\x1b[3".to_vec();
        let end = backlog.len() as u64;
        // The layout parser separates its last escape. Keep the enclosing
        // OSC across that split in the clipboard scanner.
        let live = backlog.split_off(unfinished_escape(&backlog));
        let replay = Replay { backlog, modes: String::new(), alternate: None, parts: Vec::new(), fullscreen: false };
        parser.hold_at(None);
        assert!(parser.attach_at(Some(replay), live, end));
        assert!(sink.bytes(b"3tail", Some(end - 1)));
        parser.arm_copy();
        let offer = b"\x1b]52;c;eA==\x07";
        assert!(sink.bytes(offer, Some(end + 4)));
        parser.settle();
        assert!(!std::iter::from_fn(|| messages.try_recv().ok()).any(|msg| matches!(msg, UiMsg::Copy(..))));
        parser.arm_copy();
        assert!(sink.bytes(offer, Some(end + 4 + offer.len() as u64)));
        assert!(std::iter::from_fn(|| messages.try_recv().ok()).any(|msg| matches!(msg, UiMsg::Copy(_, text) if text == "x")));
    }

    #[test]
    fn osc_copy_legacy_replay_carries_open_control_strings() {
        let (parser, mut messages) = Parser::start(80, 24);
        let sink = parser.sink();
        parser.hold_at(None);
        parser.replay(Replay {
            backlog: b"before\x1bPunfinished".to_vec(),
            modes: String::new(),
            alternate: None,
            parts: Vec::new(),
            fullscreen: false,
        });
        let offer = b"\x1b]52;c;eA==\x07";
        for _ in 0..2 {
            parser.arm_copy();
            assert!(sink.bytes(offer, None));
        }
        parser.settle();
        assert!(!std::iter::from_fn(|| messages.try_recv().ok()).any(|msg| matches!(msg, UiMsg::Copy(..))));
        assert!(sink.bytes(b"\x1b\\", None));
        parser.arm_copy();
        assert!(sink.bytes(offer, None));
        assert!(std::iter::from_fn(|| messages.try_recv().ok()).any(|msg| matches!(msg, UiMsg::Copy(_, text) if text == "x")));
    }

    #[test]
    fn a_target_drop_counts_only_on_the_receiving_pane_and_connection() {
        let (parser, _messages) = Parser::start(80, 24);
        parser.hold_at(Some(2));
        parser.sink().dropped(8192, Some(0), Some(1));
        parser.sink().dropped(1024, Some(0), Some(2));
        parser.settle();
        let term = parser.term.lock();
        let end = Point::new(term.bottommost_line(), term.last_column());
        let shown = term.bounds_to_string(Point::new(Line(0), Column(0)), end);
        assert!(shown.contains("dropped 1 KB of output"), "{shown}");
        assert!(!shown.contains("dropped 8 KB"));
    }

    #[test]
    fn held_output_keeps_its_link_charge_until_alignment_and_parsing() {
        let (parser, _messages) = Parser::start(80, 24);
        let budget = crate::OutputBudget::default();
        parser.hold_at(Some(1));
        assert!(parser.sink().metered(b"ab", Some(0), Some(1), budget.reserve(2)));
        assert!(budget.reserve(crate::OutputBudget::BYTES).is_none());
        assert!(parser.attach_at(None, Vec::new(), 1));
        parser.settle();
        assert!(budget.reserve(crate::OutputBudget::BYTES).is_some());
    }

    #[test]
    fn replay_cuts_at_the_source_size_before_reflowing_history_into_the_latest_size() {
        for (cols, rows, resize) in [(16, 8, None), (4, 2, None), (8, 3, Some((4, 6)))] {
            let (parser, _rx) = Parser::start(cols, rows);
            let (release, wait) = channel();
            parser.hold_at(None);
            parser.mark(move || wait.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
            let backlog = b"history\r\nscreen1\r\nscreen2\r\nscreen3".to_vec();
            let end = backlog.len() as u64;
            let replay = Replay {
                backlog,
                modes: String::new(),
                alternate: Some([false, false]),
                parts: vec![BacklogPart { end, cols: 8, rows: 3 }],
                fullscreen: false,
            };
            assert!(parser.attach_at(Some(replay), Vec::new(), end));
            let (cols, rows) = resize.unwrap_or((cols, rows));
            parser.term.lock().resize(TermSize::new(cols, rows));
            release.send(()).unwrap();
            parser.settle();
            let term = parser.term.lock();
            let grid = term.grid();
            assert_eq!((grid.columns(), grid.screen_lines()), (cols, rows));
            assert_eq!(grid.history_size(), "history".len().div_ceil(cols));
            let line = |r| (0..cols).map(|c| grid[Line(r)][Column(c)].c).collect::<String>();
            let history: String = (-(grid.history_size() as i32)..0).map(line).collect();
            assert_eq!(history.trim_end(), "history");
            assert!((0..rows as i32).all(|r| line(r).trim().is_empty()));
            assert_eq!(grid.cursor.point.line, Line(0));
            assert_eq!(grid.saved_cursor.point.line, Line(0));
        }
    }

    #[test]
    fn replay_parts_fit_the_backlog_and_the_terminal() {
        let valid = BacklogPart { end: 12, cols: 80, rows: 24 };
        assert!(valid_parts(&[valid], 12, "ab"));
        assert!(!valid_parts(&[valid, valid], 12, "ab"));
        assert!(!valid_parts(&[BacklogPart { end: 9, ..valid }, valid], 12, ""));
        assert!(!valid_parts(&[BacklogPart { end: 11, ..valid }, valid], 12, "\u{00e9}"));
        assert!(!valid_parts(&[BacklogPart { cols: u16::MAX, ..valid }], 12, "ab"));
        assert!(!valid_parts(&[BacklogPart { rows: 0, ..valid }], 12, "ab"));
    }

    #[test]
    fn a_replacement_relay_cannot_feed_the_same_panes_old_output_or_reply() {
        let (parser, mut messages) = Parser::start(80, 24);
        let sink = parser.sink();
        parser.hold_at(Some(1));
        assert!(parser.attach_at(None, Vec::new(), 0));
        assert!(sink.bytes_at(b"\x1b[5n", Some(0), Some(1)));
        parser.settle();
        parser.hold_at(Some(2));
        assert!(sink.bytes_at(b"\x1b[5n", Some(4), Some(1)));
        assert!(sink.bytes_at(b"\x1b[5n", Some(4), Some(2)));
        assert!(parser.attach_at(None, Vec::new(), 4));
        parser.settle();
        let mut origins = Vec::new();
        while let Ok(message) = messages.try_recv() {
            if let UiMsg::Reply(_, _, relay) = message {
                origins.push(relay);
            }
        }
        assert_eq!(origins, [Some(1), Some(2)]);
    }

    #[test]
    fn live_and_held_pieces_share_a_count_limit_even_when_bytes_fit() {
        let (parser, _messages) = Parser::start(80, 24);
        let (release, wait) = channel();
        parser.mark(move || {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(2));
        });
        let sink = parser.sink();
        for _ in 0..PIECES_MAX / 2 {
            assert!(sink.bytes(b"x", None));
        }
        parser.hold_at(None);
        for _ in 0..PIECES_MAX {
            assert!(sink.bytes(b"", None));
            assert!(sink.bytes(b"x", None));
        }
        assert_eq!(parser.budget.pieces.load(Ordering::Acquire), PIECES_MAX);
        assert_eq!(parser.budget.output.load(Ordering::Acquire), PIECES_MAX);
        assert!(parser.attach_at(None, Vec::new(), 0));
        release.send(()).unwrap();
        parser.settle();
        assert_eq!(parser.budget.pieces.load(Ordering::Acquire), 0);
    }

    #[test]
    fn an_osc_payload_is_cut_and_still_ends() {
        let mut cap = OscCap::default();
        let long = format!("\x1b]0;{}\x07after", "t".repeat(OSC_MAX * 2));
        // Split across chunks as the session's output comes.
        let mut out = Vec::new();
        for piece in long.as_bytes().chunks(1000) {
            out.extend_from_slice(&cap.cap(piece));
        }
        assert_eq!(out.len(), 2 + OSC_MAX + 1 + 5);
        assert!(out.ends_with(b"\x07after"));
        // Anything short passes as it is, borrowed.
        assert!(matches!(cap.cap(b"\x1b]8;;http://x\x1b\\link\x1b[1m"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_chunk_is_placed_against_the_backlogs_end() {
        assert_eq!(cut(10, 0, 4), Cut::Before);
        assert_eq!(cut(10, 6, 4), Cut::Before, "ends where the backlog does");
        assert_eq!(cut(10, 8, 4), Cut::From(2));
        assert_eq!(cut(10, 10, 4), Cut::From(0));
        assert_eq!(cut(10, 11, 4), Cut::Gap);
    }

    #[test]
    fn an_escape_left_unfinished_is_found_where_it_starts() {
        for (bytes, at) in [
            (&b"text"[..], 4),
            (b"a\x1b[1m", 5),
            (b"a\x1b[?20", 1),
            (b"a\x1b", 1),
            (b"a\x1b]0;tit", 1),
            (b"a\x1b]0;title\x07b", 12),
            (b"a\x1b]0;title\x1b\\", 12),
            (b"a\x1bP1$r", 1),
            (b"a\x1b(B", 4),
            (b"a\x1b(", 1),
            (b"a\x1bc", 3),
            (b"a\x1b[12\x18", 6),
        ] {
            assert_eq!(unfinished_escape(bytes), at, "{:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn output_past_the_budget_is_dropped_and_said() {
        let budget = Budget::default();
        assert!(Budget::take(&budget.output, &budget.output_dropped, OUTPUT_MAX, OUTPUT_MAX));
        assert!(!Budget::take(&budget.output, &budget.output_dropped, 2048, OUTPUT_MAX));
        Budget::release(&budget.output, OUTPUT_MAX);
        assert!(Budget::take(&budget.output, &budget.output_dropped, 10, OUTPUT_MAX));
        assert_eq!(budget.said().as_deref(), Some("\r\n\x1b[31m[dropped 2 KB of output: the pane fell behind]\x1b[0m\r\n"));
        assert_eq!(budget.said(), None, "said once");
    }
}
