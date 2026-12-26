//! A terminal pane: one CLI session running in Luna's core, shown and typed
//! into. The grid and the parser are alacritty_terminal's; everything around
//! them is the pane's own.
//!
//! - The session's output reaches the pane through its `OutputSink`
//!   (parser.rs), on the thread that reads the core's line, and is parsed on
//!   the pane's parser thread: never on the window's thread, never through
//!   the inbox. The parser wakes the pane to draw; an idle session draws
//!   nothing, and nothing blinks, so nothing runs on a timer.
//! - The pane starts or reattaches its session (`SessionSpec`) once the core
//!   is up, and waits, saying so, while it is found or replaced; a core
//!   replaced or found again under it (a new epoch, models.rs `CoreLink`)
//!   and the core's own `pty://start-over` start it over, as the page's
//!   `startOver` does. A reattach rebuilds scrollback from the backlog and
//!   puts the session's modes back, then the output from the backlog's end
//!   on, exactly, by the offsets the core numbers it with (`replay_at`;
//!   from an older core, it drops what came meanwhile, `replay`). It says
//!   it is reattaching, takes no input until the modes are parsed, and
//!   starts over if output was missed, the modes cannot be read or it takes
//!   past `REATTACH_WAIT`. Its exit and the input it refused are said in the
//!   pane.
//! - A start refused while Luna has no copy of the CLI yet (a fresh install,
//!   its first download under way or failed) waits for one (`Phase::ForCli`),
//!   saying how far the download has got, or why it failed with a Retry, from
//!   the CLI's status the status bar keeps (status/ `Vitals`), and starts once
//!   the copy is in.
//! - Keys (keys.rs), the mouse (mouse.rs), the IME, paste and drop
//!   (paste.rs) go to the session as `write_session`, its size as
//!   `resize_session` (io.rs); selection and scrollback stay in the pane.
//!   What is typed while a paste waits for the clipboard (`CLIPBOARD_WAIT`
//!   at most) goes after the paste, `QUEUE_MAX` of it at most, keys encoded
//!   only as they go (`send_input`); replies to the program's queries go on
//!   a lane of their own, not counted as typing, and are not held back with
//!   the input (`Io::reply`).
//! - It paints with element.rs, in the window's theme (colors.rs).

mod boxdraw;
pub mod colors;
mod element;
mod io;
#[cfg(test)]
pub(crate) use io::HELD_GAP;
mod attachment;
mod copied;
mod keys;
pub(crate) mod links;
mod mouse;
mod osc_copy;
mod parser;
pub mod paste;
#[cfg(luna_test)]
mod probe;

#[cfg(any(test, feature = "shots"))]
pub mod bench;
#[cfg(test)]
mod tests;

use crate::desktop::{Clip, ClipboardGuard, Pending};
use crate::dialogs::choice::{self, CodexDefaults};
use crate::dto::LinkState;
use crate::host::{Attachment, OutputSink, cmd};
use crate::models::Models;
use crate::scale::u;
use crate::selector::Selector;
use crate::status::dto::CliStatus;
use crate::status::vitals::provider_key;
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use element::{Geom, Metrics, TermElement};
use futures::StreamExt;
use futures::channel::{mpsc::UnboundedReceiver, oneshot};
use futures::future::Either;
use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, DragMoveEvent, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle, Focusable, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, Task,
    UTF16Selection, Window, actions, div, point, px, size,
};
use io::Io;
use keys::Mods;
use parser::{Parser, UiMsg};
use paste::{Provider, Quoting};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

actions!(terminal, [Copy, CopyOrInterrupt, Paste]);

/// The key context the pane's bindings live in.
const CONTEXT: &str = "Terminal";

/// The pane's text size at 100%; the font is the window's one (font.rs).
/// It is drawn at the window's scale (scale.rs): a change of it measures
/// the cells again and sizes the PTY to the new grid (element.rs).
pub const FONT_SIZE: Pixels = px(14.);

/// How long the repaint nudge keeps the PTY a row shorter at least (the
/// page's 60 ms).
const NUDGE: Duration = Duration::from_millis(60);

/// How long after that a CLI busy or slow to reach may take to paint at the
/// row less: past it the row goes back all the same, and the log says so.
const REPAINT_WAIT: Duration = Duration::from_secs(5);

/// How long a size the host refused waits before it is sent again (io.rs).
const RESIZE_RETRY: Duration = Duration::from_millis(250);

/// The most of the parser's messages the window's thread takes in one turn.
const UI_BATCH: usize = 64;

/// How long a reattach may take to have its backlog and the session's modes
/// parsed: past it, the pane starts the session over rather than take input
/// with modes it does not know.
const REATTACH_WAIT: Duration = Duration::from_secs(15);

/// The most starts a pane waiting for its CLI asks while the status bar has
/// a version and the core still refuses for want of one (`cli_restarts`).
const CLI_RESTARTS: u8 = 2;

/// How long a paste waits for the clipboard: past it, the paste is dropped,
/// said in the pane, and what waited behind it goes.
const CLIPBOARD_WAIT: Duration = Duration::from_secs(5);

/// The most input waiting behind pastes still reading the clipboard: past
/// it, more is dropped, and said once.
const QUEUE_MAX: usize = 256;

/// The keys the pane takes before the session sees them, as the page's
/// terminal has them (src/features/panes/terminal/keys.ts and the WebView's
/// own clipboard keys): Ctrl+C copies a selection and is ^C without one;
/// Ctrl+V, Ctrl+Shift+V and Shift+Insert paste; Ctrl+Shift+C and Ctrl+Insert
/// copy; on macOS Cmd+C and Cmd+V as well.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        // Leave these to take_key so they use the same PTY input queue as
        // the other terminal keys. Root still handles them outside a terminal.
        KeyBinding::new("tab", gpui::NoAction, Some(CONTEXT)),
        KeyBinding::new("shift-tab", gpui::NoAction, Some(CONTEXT)),
        KeyBinding::new("ctrl-c", CopyOrInterrupt, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-c", Copy, Some(CONTEXT)),
        KeyBinding::new("ctrl-insert", Copy, Some(CONTEXT)),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-c", Copy, Some(CONTEXT))]);
}

fn is_paste_key(key: &gpui::Keystroke) -> bool {
    let m = key.modifiers;
    if m.alt || m.function {
        return false;
    }
    match key.key.as_str() {
        "v" => (m.control && !m.platform) || (cfg!(target_os = "macos") && m.platform && !m.control && !m.shift),
        "insert" => m.shift && !m.control && !m.platform,
        _ => false,
    }
}

/// The session a pane shows, and how it is started: `start` is
/// `cmd::ENSURE_CLAUDE_SESSION` or `cmd::ENSURE_CODEX_SESSION`, `args` the
/// page's arguments for it (src/features/panes/terminals.ts `startSession`).
/// Starting a session that runs already reattaches to it.
#[derive(Clone, Debug)]
pub struct SessionSpec {
    pub id: String,
    pub provider: Provider,
    pub start: &'static str,
    pub args: Value,
}

/// What a start answers (`Attached` in pty/spawn.rs):
/// from a core that numbers its output, also the text offset
/// the backlog ends at and the session's modes as of there.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attached {
    #[serde(default)]
    backlog: String,
    #[serde(default)]
    generation: u64,
    #[serde(default)]
    backlog_end: Option<u64>,
    #[serde(default)]
    modes: Option<String>,
    #[serde(default)]
    alternate: Option<[bool; 2]>,
    #[serde(default)]
    parts: Vec<crate::dto::BacklogPart>,
    #[serde(default)]
    skills_unhidden: usize,
}

pub(crate) fn valid_guest_attachment(value: &Value) -> bool {
    Attached::deserialize(value).is_ok_and(|a| {
        a.generation > 0
            // The core trims at 2 MiB plus slack, and lossy UTF-8 conversion
            // may expand an individual scrollback byte into three.
            && a.backlog.len() <= 7 * 1024 * 1024
            && a.backlog_end.is_some_and(|end| parser::valid_parts(&a.parts, end, &a.backlog))
            && a.modes.is_none_or(|m| m.len() <= 64 * 1024)
    })
}

/// Where the pane's session stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// For the core to be up: then it starts.
    Waiting,
    /// Its start is asked and not answered yet.
    Starting,
    /// It runs; its exit carries this spawn's number.
    Live(u64),
    /// It exited, or could not start; the pane says which.
    Ended,
    /// Its start was refused while Luna had no copy of its CLI: it waits for
    /// Luna's first download of it, and starts once that is in.
    ForCli,
    /// Sign-in was closed. No more starts, even on a new coordinator.
    Closing,
}

/// A pane's session ended: told to whoever shows the pane for more than a
/// chat's own (the sign-in window closes on it). `code` is the CLI's exit
/// code, none when the host could not read it.
pub struct Exited {
    pub code: Option<u32>,
}

impl EventEmitter<Exited> for TermPane {}

impl Drop for TermPane {
    /// A quiet session, or a chat deleted, sends no further chunk for the
    /// host to find the pane gone by.
    fn drop(&mut self) {
        let sink: std::sync::Arc<dyn OutputSink> = self.parser.sink();
        self.models.host.unroute_output(&self.spec.id, &sink);
    }
}

/// Input waiting behind a paste whose clipboard has not been read yet.
enum Queued {
    /// A paste: its clipboard once read, None if it could not be.
    Paste { id: u64, clip: Option<Option<Clip>>, guest_busy: Option<bool> },
    /// Blocks input queued after a complete upload while it publishes.
    Attachment(Option<Vec<String>>),
    /// Input from the IME or a drop, with whether to trace it as typing.
    Input(String, bool),
    /// A key, encoded as it goes, by the modes the program has then.
    Key(HeldKey),
}

/// A key waiting behind a paste.
struct HeldKey {
    key: String,
    key_char: Option<String>,
    mods: Mods,
    prefer_text: bool,
}

impl HeldKey {
    fn of(k: &keys::Key) -> HeldKey {
        HeldKey { key: k.key.to_owned(), key_char: k.key_char.map(str::to_owned), mods: k.mods, prefer_text: k.prefer_text }
    }

    fn key(&self) -> keys::Key<'_> {
        keys::Key { key: &self.key, key_char: self.key_char.as_deref(), mods: self.mods, prefer_text: self.prefer_text }
    }
}

struct Marked {
    text: String,
    /// The IME's selection inside `text`, in UTF-16 units.
    selected: Range<usize>,
}

struct ReportedSelection {
    start: (usize, usize),
    multiple_click: bool,
    dragged: bool,
}

pub struct TermPane {
    models: Models,
    spec: SessionSpec,
    login_scope: Option<Attachment>,
    // Even a superseded ensure may still create a session in the guest.
    login_starts: Vec<oneshot::Receiver<()>>,
    scope: Attachment,
    focus: FocusHandle,
    parser: Parser,
    io: Rc<Io>,
    geom: Rc<Cell<Geom>>,
    metrics: Rc<Cell<Option<Metrics>>>,
    /// Its rows as last drawn; none while it is off the board.
    pub(crate) drawn: Rc<std::cell::RefCell<element::Drawn>>,
    phase: Phase,
    skills_unhidden: usize,
    /// The core's epoch (models.rs `CoreLink::epoch`) the last start was
    /// asked in: a newer one means the session's core was replaced or found
    /// again under it, and it starts over.
    epoch: u64,
    /// Counts the starts asked: an answer to an older one is dropped.
    asked: u64,
    /// It ran once in this pane: a start after that begins on a clean grid.
    ran: bool,
    /// The CLI's status had no copy of it, or was not known yet, when the
    /// last start was asked: a refusal answered once a copy is in is the
    /// copy's coming too late, and the start is asked again, once (the next
    /// start finds the copy known).
    cli_absent: bool,
    /// Whether the status bar has a version of this pane's CLI, as of its
    /// last change (`on_cli`), None before it knows the CLI: what `start`
    /// goes by, as a start may run inside the status bar's own update (an
    /// update called off starts its panes again), where the bar cannot be read.
    cli_installed: Option<bool>,
    /// Starts `on_cli` asked since the session last ran: a core that keeps
    /// refusing with no version while the status bar has one (a copy
    /// damaged since) ends the pane after `CLI_RESTARTS` rather than loop.
    cli_restarts: u8,
    sandbox_refused: bool,
    /// The approval the chat would run with on that retry, in words
    /// (`retry_approval`); None until it is known.
    retry_with: Option<String>,
    /// An adopted orphan's first start was refused, its session gone: this
    /// pane starts nothing again by itself (a core come up or replaced, a
    /// start-over, a CLI's download), as each would launch a CLI nobody
    /// asked for. The pane that shows the chat next is a new one.
    adopt_gone: bool,
    /// Exits heard while the start was in flight, by spawn number.
    heard: Vec<(u64, bool)>,
    /// The code of the last exit heard, for the one `exited` tells of.
    exit_code: Option<u32>,
    /// The start (`asked`) whose backlog and modes are on their way to the
    /// parser: input waits for them, and the pane says it is reattaching.
    attaching: Option<u64>,
    /// The repaint nudge under way; dropped, it ends (`io::Nudge`).
    nudge: Task<()>,
    /// The parser's number for the last hold (`Parser::hold`), which a gap
    /// it tells of carries.
    round: u64,
    /// Whether the theme was dark when the program last heard of it from this
    /// pane, or could ask; None when a report could not be sent
    /// (`follow_theme`).
    theme_told: Option<bool>,
    marked: Option<Marked>,
    /// Input held behind a paste still reading the clipboard, in order.
    queue: VecDeque<Queued>,
    /// Input past `QUEUE_MAX` was dropped and said, since the queue was
    /// last empty.
    queue_full: bool,
    /// Counts the pastes asked, to match a clipboard read to its place.
    pastes: u64,
    attachment: Option<attachment::Status>,
    selecting: bool,
    /// Start cell of a left selection reported to the CLI, and whether it
    /// grew into a drag or multiple click.
    reported_selection: Option<ReportedSelection>,
    cli_selection: bool,
    copy_hint: Option<(String, Task<()>)>,
    /// Buttons pressed while the program reports the mouse, by
    /// `button_index`, so overlapping presses release the right one.
    pressed: [bool; 3],
    last_cell: Option<(usize, usize)>,
    link_start_folder: String,
    link_cell: Option<(usize, usize)>,
    link_preview_scroll: Option<(links::Link, usize)>,
    pressed_link: Option<links::Link>,
    scroll_acc: f32,
    /// Files dragged in from outside the window, while they are over the
    /// pane (`drag_moved`).
    dragging: Option<Vec<std::path::PathBuf>>,
    /// A pane of the board or the peek shows it (board.rs keeps this): one
    /// kept warm out of sight is not started again in a new core, and the
    /// board lets it go (`Board::drop_hidden`).
    pub(crate) shown: bool,
    /// Times rendered, for the tests that hold renders to what changed.
    pub(crate) renders: usize,
    #[cfg(feature = "shots")]
    pub(crate) bench: Option<Rc<std::cell::RefCell<bench::FrameStats>>>,
    _events: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl TermPane {
    #[cfg(luna_test)]
    pub(crate) fn fixture_contains(&self, marker: &str, include_history: bool) -> bool {
        use alacritty_terminal::grid::Dimensions;
        let term = self.parser.term.lock();
        let grid = term.grid();
        let history = if include_history { grid.history_size().min(512) as i32 } else { 0 };
        (-history..grid.screen_lines() as i32)
            .any(|line| (0..grid.columns()).map(|col| grid[Line(line)][Column(col)].c).collect::<String>().contains(marker))
    }

    pub fn new(models: Models, spec: SessionSpec, window: &mut Window, cx: &mut Context<Self>) -> TermPane {
        Self::with_scope(models, spec, None, window, cx)
    }

    pub(crate) fn new_bound(models: Models, spec: SessionSpec, scope: Attachment, window: &mut Window, cx: &mut Context<Self>) -> TermPane {
        Self::with_scope(models, spec, Some(scope), window, cx)
    }

    fn with_scope(
        models: Models,
        spec: SessionSpec,
        login_scope: Option<Attachment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TermPane {
        let (parser, rx) = Parser::start(80, 24);
        #[cfg(luna_test)]
        if let Some(scope) = &login_scope {
            parser.signin.enable_for(scope, &spec, cx);
        }
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.observe(&models.shell, |this, _, cx| {
                this.follow_theme(false, cx);
                cx.notify();
            }),
            cx.observe(&models.core, |this, _, cx| this.on_core(cx)),
            cx.observe(&models.status, |this, _, cx| this.on_cli(cx)),
            cx.subscribe(&models.core, |this, _, _: &crate::models::NewEpoch, cx| this.on_core(cx)),
            cx.on_focus_in(&focus, window, |this, _, cx| this.report_focus(true, cx)),
            cx.on_focus_out(&focus, window, |this, _, _, cx| this.report_focus(false, cx)),
            cx.observe_window_activation(window, |this, window, _| {
                if !window.is_window_active() {
                    this.cancel_osc_copy();
                }
            }),
        ];
        models.panes.borrow_mut().push(cx.weak_entity());
        let cli_installed = models.status.read(cx).clis().iter().find(|s| s.provider == Some(spec.provider)).map(|s| s.version.is_some());
        let events = cx.spawn_in(window, async move |this, cx| pump(this, rx, cx).await);
        let (retry_tx, retry_rx) = futures::channel::mpsc::unbounded();
        cx.spawn(async move |this, cx| retry_sizes(this, retry_rx, cx).await).detach();
        let scope = login_scope.clone().unwrap_or_else(|| Attachment::capture(&models.host));
        let io = Rc::new(Io::new(scope.clone(), spec.id.clone(), retry_tx));
        let link_start_folder = Self::start_folder(&models, &spec, cx);
        let mut pane = TermPane {
            models,
            spec,
            login_scope,
            login_starts: Vec::new(),
            scope,
            focus,
            parser,
            io,
            geom: Rc::new(Cell::new(Geom::default())),
            metrics: Rc::new(Cell::new(None)),
            drawn: Rc::default(),
            phase: Phase::Waiting,
            skills_unhidden: 0,
            epoch: 0,
            asked: 0,
            ran: false,
            cli_absent: false,
            cli_installed,
            cli_restarts: 0,
            sandbox_refused: false,
            retry_with: None,
            adopt_gone: false,
            heard: Vec::new(),
            exit_code: None,
            attaching: None,
            nudge: Task::ready(()),
            round: 0,
            theme_told: None,
            marked: None,
            queue: VecDeque::new(),
            queue_full: false,
            pastes: 0,
            attachment: None,
            selecting: false,
            reported_selection: None,
            cli_selection: false,
            copy_hint: None,
            pressed: [false; 3],
            last_cell: None,
            link_start_folder,
            link_cell: None,
            link_preview_scroll: None,
            pressed_link: None,
            scroll_acc: 0.0,
            dragging: None,
            shown: true,
            renders: 0,
            #[cfg(feature = "shots")]
            bench: None,
            _events: events,
            _subscriptions: subscriptions,
        };
        pane.show_attachment_notice(cx);
        pane.on_core(cx);
        pane
    }

    pub fn id(&self) -> &str {
        &self.spec.id
    }

    /// Whether what is typed into it now goes to its session.
    #[cfg(luna_test)]
    pub(crate) fn takes_input(&self) -> bool {
        self.io.takes_input()
    }

    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    /// Its session exited, or could not start, and nothing started it since.
    pub(crate) fn ended(&self) -> bool {
        self.phase == Phase::Ended
    }

    /// Close the start gate before handing off all outstanding ensures.
    /// Their replies may be stale, so cleanup cannot rely on the phase
    /// reaching Live to know whether the guest needs a kill.
    pub(crate) fn close_login(&mut self) -> Option<Vec<oneshot::Receiver<()>>> {
        self.login_starts.retain_mut(|wait| matches!(wait.try_recv(), Ok(None)));
        let kill = !self.login_starts.is_empty() || matches!(self.phase(), Phase::Starting | Phase::Live(_));
        self.phase = Phase::Closing;
        self.shown = false;
        self.attaching = None;
        self.queue.clear();
        self.cancel_attachment("login-closed");
        self.io.set_live(false);
        kill.then(|| std::mem::take(&mut self.login_starts))
    }

    /// A new coordinator can vouch for the same guest reader. Rebind
    /// subsequent input only. Never transfer queued paste or a pending ask.
    pub(crate) fn reconcile(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Closing {
            return;
        }
        let now = Attachment::capture(&self.models.host);
        if self.scope.same_reader(&now) && !self.scope.same(&now) {
            self.attachment_link_lost();
            self.queue.clear();
            let cut = self.io.bind(now.clone());
            if self.login_scope.is_some() {
                self.login_scope = Some(now.clone());
            }
            self.scope = now;
            if self.phase == Phase::Starting || self.attaching.is_some() || (self.shown && self.phase == Phase::Waiting) {
                // A reply (including the mode read during replay) was
                // fenced out. Reattach only the unfinished start.
                let heard = std::mem::take(&mut self.heard);
                self.start(cx);
                self.heard = heard;
            } else if cut {
                self.nudge_repaint(None, cx);
            }
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        // A drop can type immediately, before the next focus event.
        // Sign-in windows have no board place.
        if self.login_scope.is_none() {
            self.models.workspace.update(cx, |ws, cx| ws.focus_terminal(&self.spec.id, cx));
        }
        window.focus(&self.focus, cx);
    }

    /// The core's line changed: a pane waiting starts its session once the
    /// core is up; one whose core went away waits for the next, and starts
    /// (resumes, or reattaches) there. So does one, whatever its phase, whose
    /// core was replaced or found again while it was not looking: the
    /// `core://state` events in between can have been folded into the last
    /// (host.rs `event::LATEST`), and the epoch still tells.
    /// One not shown starts nothing: the board lets it go.
    fn on_core(&mut self, cx: &mut Context<Self>) {
        if self.adopt_gone || self.phase == Phase::Closing {
            return cx.notify();
        }
        let core = self.models.core.read(cx);
        let (up, epoch) = (core.link().state == LinkState::Up, core.epoch());
        match (up, self.phase) {
            (true, Phase::Waiting) if self.shown => self.start(cx),
            (true, _) if epoch != self.epoch && self.shown => {
                self.attachment_link_lost();
                self.start(cx);
            }
            (true, _) if epoch != self.epoch => {
                self.attachment_link_lost();
                self.phase = Phase::Waiting;
                self.io.set_live(false);
                self.attaching = None;
                self.queue.clear();
            }
            (true, Phase::ForCli) => self.on_cli(cx),
            (false, Phase::Starting | Phase::Live(_)) => {
                self.attachment_link_lost();
                self.phase = Phase::Waiting;
                self.io.set_live(false);
                self.attaching = None;
                self.queue.clear();
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    /// `pty://start-over`: the core closed every session (for a shutdown of
    /// the PC that was then taken back, power/machine.rs), and each pane
    /// starts its own over, at once, or once the core is up.
    pub(crate) fn start_over(&mut self, cx: &mut Context<Self>) {
        if self.adopt_gone || self.phase == Phase::Closing {
            return;
        }
        if self.models.core.read(cx).link().state == LinkState::Up {
            self.start(cx);
        } else {
            self.attachment_link_lost();
            self.phase = Phase::Waiting;
            self.io.set_live(false);
            self.attaching = None;
            self.queue.clear();
            cx.notify();
        }
    }

    /// The attach of start `asked` went wrong (`why`): the session is asked
    /// for again, at once or once the core is up, rather than take input
    /// with modes the pane does not know or output it missed.
    fn start_again(&mut self, why: &str, cx: &mut Context<Self>) {
        log::warn!("{} {}: {why}; starting it over", self.spec.start, self.spec.id);
        self.start_over(cx);
    }

    /// Whether start `asked` is still the pane's, in the core it was asked
    /// in: an answer or a completion of anything older is dropped.
    fn current(&self, asked: u64, cx: &App) -> bool {
        asked == self.asked && self.epoch == self.models.core.read(cx).epoch() && self.scope.ensure_current().is_ok()
    }

    /// Asks the core for the session: started, or reattached if it runs. Its
    /// output is held from here until the answer, so a backlog comes first;
    /// it takes no input until then. The chat's launch is asked for as it is
    /// now (`Workspace::spec_of`): its session id, account, folder and flags
    /// may have come or changed since the pane was made, and a start with
    /// the old ones could begin a new conversation in place of resuming.
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.phase == Phase::Closing {
            return;
        }
        self.cancel_osc_copy();
        let scope = self.login_scope.as_ref().map(Attachment::refreshed_reader).unwrap_or_else(|| Attachment::capture(&self.models.host));
        if !self.scope.same(&scope) || scope.ensure_current().is_err() {
            self.attachment_link_lost();
        }
        self.scope = scope;
        if self.scope.ensure_current().is_err() {
            self.io.set_live(false);
            self.phase = if self.scope.same_reader(&Attachment::capture(&self.models.host)) { Phase::Waiting } else { Phase::Ended };
            self.queue.clear();
            cx.notify();
            return;
        }
        if let Ok(spec) = self.models.workspace.read(cx).spec_of(&self.spec.id, cx) {
            self.spec = spec;
        }
        self.link_start_folder = Self::start_folder(&self.models, &self.spec, cx);
        self.asked += 1;
        self.epoch = self.models.core.read(cx).epoch();
        self.cli_absent = self.cli_installed != Some(true);
        self.io.set_live(false);
        // The attachment checks the generation after replay. Other queued
        // input belongs to the previous input stream and is discarded.
        self.queue.retain(|entry| matches!(entry, Queued::Attachment(_)));
        self.attaching = None;
        self.phase = Phase::Starting;
        self.sandbox_refused = false;
        self.heard.clear();
        if self.ran {
            // What the session before showed goes, as the page's new terminal
            // does without it.
            self.parser.notice("\x1bc");
        }
        let relay = self.scope.revision();
        self.io.bind(self.scope.clone());
        self.round = self.parser.hold_at(relay);
        self.models.host.route_output(&self.spec.id, self.parser.sink());
        let finished = self.login_scope.as_ref().map(|_| {
            self.login_starts.retain_mut(|wait| matches!(wait.try_recv(), Ok(None)));
            let (done, wait) = oneshot::channel();
            self.login_starts.push(wait);
            done
        });
        let answer = self.scope.call(self.spec.start, self.spec.args.clone());
        let asked = self.asked;
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if let Some(done) = finished {
                let _ = done.send(());
            }
            let _ = this.update(cx, |this, cx| this.started(asked, answer, cx));
        })
        .detach();
        cx.notify();
    }

    fn started(&mut self, asked: u64, answer: Result<Value, String>, cx: &mut Context<Self>) {
        if !self.current(asked, cx) || self.phase != Phase::Starting {
            return;
        }
        let id = self.spec.id.clone();
        let adopting = self.spec.args.get("attach").is_some_and(|a| !a.is_null());
        let attached = answer.and_then(|v| serde_json::from_value::<Attached>(v).map_err(|e| e.to_string()));
        let Attached { backlog, generation, backlog_end, modes, alternate, mut parts, skills_unhidden } = match attached {
            Ok(a) => a,
            // The core went away under the start: it waits for the next,
            // an adopted orphan's still held to its session.
            Err(_) if self.models.core.read(cx).link().state != LinkState::Up => {
                self.attachment_link_lost();
                self.phase = Phase::Waiting;
                cx.notify();
                return;
            }
            // An adopted orphan's first start, refused: the session it was
            // adopted for is gone, and nothing was started. The attempt ends
            // here, with no look for the CLI and no start after it; the chat
            // rests, and starts again only when the person shows it again
            // (`Workspace::adopt_refused`).
            Err(e) if adopting => {
                self.cancel_attachment("adoption-refused");
                log::info!("{} {}: {e}", self.spec.start, self.spec.id);
                self.parser.attach(Vec::new(), true);
                self.parser.notice(&format!("\r\n\x1b[31m[{e}]\x1b[0m\r\n"));
                self.phase = Phase::Ended;
                self.adopt_gone = true;
                self.models.workspace.update(cx, |w, cx| w.adopt_refused(&id, cx));
                cx.notify();
                return;
            }
            Err(e) => {
                log::warn!("{} {}: {e}", self.spec.start, self.spec.id);
                self.refused(asked, e, cx);
                return;
            }
        };
        // An adopted orphan's first start attached, or any other started:
        // the starts after it are any chat's (`Workspace::start_answered`).
        self.models.workspace.update(cx, |w, cx| w.start_answered(&id, cx));
        if let Some(last) = parts.last() {
            self.io.found([last.cols, last.rows]);
        }
        self.ran = true;
        self.cli_restarts = 0;
        self.attachment_generation(generation);
        self.phase = Phase::Live(generation);
        self.skills_unhidden = skills_unhidden;
        // It ended before its start had answered: what it printed, then that;
        // what came meanwhile only where there is no backlog to have it.
        if let Some((_, sandbox_unavailable)) = self.heard.iter().find(|(g, _)| *g == generation).copied() {
            let fresh = backlog.is_empty();
            self.parser.attach(backlog.into_bytes(), fresh);
            self.exited(sandbox_unavailable, cx);
            return;
        }
        if backlog.is_empty() && backlog_end.unwrap_or(0) == 0 {
            // A fresh session: its PTY starts at a placeholder size, so this
            // is its first real resize, and the CLI paints itself. What it
            // printed meanwhile is all there is, from its first byte on.
            let whole = match backlog_end {
                Some(end) => self.parser.attach_at(None, Vec::new(), end),
                None => {
                    self.parser.attach(Vec::new(), true);
                    true
                }
            };
            if !whole {
                self.start_again("output was missed while it started", cx);
                return;
            }
            self.io.set_live(true);
            self.io.set_typing(true);
            // Its queries are answered from here on, with this theme.
            self.theme_told = Some(self.models.shell.read(cx).dark());
            self.drain_input(cx);
            cx.notify();
            return;
        }
        match (backlog_end, modes) {
            (Some(end), Some(modes)) => {
                if parser::valid_parts(&parts, end, &backlog) {
                    for part in &mut parts {
                        part.end -= end - backlog.len() as u64;
                    }
                } else {
                    parts.clear();
                }
                let replay = parser::Replay {
                    backlog: backlog.into_bytes(),
                    modes,
                    alternate,
                    parts,
                    fullscreen: self.spec.provider == Provider::Claude && self.login_scope.is_none(),
                };
                self.replay_at(asked, replay, end, cx);
            }
            _ => self.replay(asked, backlog, cx),
        }
    }

    /// Start `asked` was refused (`why`): the CLI's status is asked afresh,
    /// the pane still starting meanwhile. With no copy of the CLI it waits
    /// for one (`Phase::ForCli`); one that came since the start was asked
    /// starts it again; otherwise, or with no status to go by, the start
    /// failed and the pane says why.
    fn refused(&mut self, asked: u64, why: String, cx: &mut Context<Self>) {
        if self.scope.session_paths().is_guest()
            && self.spec.provider == Provider::Codex
            && why == crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE
        {
            self.offer_full_access(cx);
            self.start_failed(&why, cx);
            return;
        }
        let status = self.scope.call(crate::status::cmd::CLI_STATUS, json!({ "provider": provider_key(self.spec.provider) }));
        cx.spawn(async move |this, cx| {
            let status = status.await.ok().and_then(|v| serde_json::from_value::<CliStatus>(v).ok());
            let _ = this.update(cx, |this, cx| {
                if !this.current(asked, cx) || this.phase != Phase::Starting {
                    return;
                }
                if let Some(status) = status {
                    let installed = status.version.is_some();
                    // The answer may be older than an event the status bar
                    // took meanwhile: it goes in only where the bar knows
                    // nothing of this CLI, or no version where the answer has
                    // one (a first copy, once in, stays).
                    let newer = this.cli(cx).is_none_or(|known| known.version.is_none() && installed);
                    if newer {
                        this.models.status.update(cx, |v, cx| v.take_cli(status, cx));
                    }
                    // No copy, or one in since the start was asked: either
                    // way `on_cli` starts it once the bar has a version, the
                    // pane is shown and the core up; at once if all are so.
                    let looping = this.cli(cx).is_some_and(|s| s.version.is_some()) && this.cli_restarts >= CLI_RESTARTS;
                    if (!installed || this.cli_absent) && !looping {
                        log::info!("{} {}: waits for Luna's first copy of the CLI", this.spec.start, this.spec.id);
                        this.phase = Phase::ForCli;
                        this.on_cli(cx);
                        return;
                    }
                }
                this.start_failed(&why, cx);
            });
        })
        .detach();
    }

    fn start_failed(&mut self, why: &str, cx: &mut Context<Self>) {
        self.parser.attach(Vec::new(), true);
        self.parser.notice(&format!("\r\n\x1b[31m[failed to start session: {why}]\x1b[0m\r\n"));
        self.cancel_attachment("start-failed");
        self.phase = Phase::Ended;
        cx.notify();
    }

    /// Offers `retry_full_access`, which passes the sandbox alone: the
    /// approval that goes with it is said beside it.
    fn offer_full_access(&mut self, cx: &mut Context<Self>) {
        self.sandbox_refused = true;
        self.retry_with = retry_approval(&self.spec.args, None);
        if self.retry_with.is_some() {
            return;
        }
        let args = json!({
            "accountPath": self.spec.args["accountPath"],
            "folder": self.spec.args["folder"],
            "trustFolder": self.spec.args["trustFolder"],
        });
        let said = crate::panels::ask::<CodexDefaults>(&self.scope, crate::dialogs::cmd::CODEX_DEFAULTS, args);
        let asked = self.asked;
        cx.spawn(async move |this, cx| {
            let said = said.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.retry_with = retry_approval(&this.spec.args, Some(said.ok()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The same, for the shots.
    #[cfg(feature = "shots")]
    pub(crate) fn demo_sandbox_refused(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Ended;
        (self.spec.args["approval"], self.spec.args["resume"]) = (json!(""), Value::Null);
        self.parser.notice(&format!("\r\n{}\r\n", crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE));
        self.offer_full_access(cx);
    }

    fn retry_full_access(&mut self, cx: &mut Context<Self>) {
        if !self.sandbox_refused || self.phase != Phase::Ended || self.scope.ensure_current().is_err() {
            return;
        }
        let id = &self.spec.id;
        match self.models.workspace.update(cx, |w, cx| w.choose_codex_full_access(id, cx)) {
            Ok(()) => self.start_over(cx),
            Err(why) => self.parser.notice(&format!("\r\n[{why}]\r\n")),
        }
    }

    /// The CLI's status, as the status bar keeps it, of this pane's provider.
    fn cli<'a>(&self, cx: &'a App) -> Option<&'a CliStatus> {
        self.models.status.read(cx).clis().iter().find(|s| s.provider == Some(self.spec.provider))
    }

    /// The status bar's model moved: a pane waiting for its CLI starts once a
    /// copy is in, if it is shown and the core is up (a pane not shown
    /// starts once it is, `set_shown`), and says how far the download has
    /// got otherwise.
    fn on_cli(&mut self, cx: &mut Context<Self>) {
        self.cli_installed = self.cli(cx).map(|s| s.version.is_some());
        if self.phase != Phase::ForCli || self.adopt_gone {
            return;
        }
        let up = self.models.core.read(cx).link().state == LinkState::Up;
        if self.shown && up && self.cli(cx).is_some_and(|s| s.version.is_some()) {
            self.cli_restarts = self.cli_restarts.saturating_add(1);
            self.start(cx);
        } else {
            cx.notify();
        }
    }

    /// A pane waiting for its CLI or a connection resumes when visible.
    pub(crate) fn set_shown(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.cancel_osc_copy();
            crate::diagnostics::keys::detach(self.parser.route(), "left-pane");
        }
        self.shown = on;
        if !on {
            self.drawn.take();
        }
        if !on && self.scope.session_paths().is_guest() {
            if self.attachment_running() {
                let id = self.spec.id.clone();
                self.models.workspace.update(cx, |ws, cx| ws.attachment_left_board(id, attachment::LEFT_BOARD, cx));
            }
            self.cancel_attachment("left-board");
            for entry in &mut self.queue {
                if let Queued::Paste { guest_busy, .. } = entry {
                    *guest_busy = None;
                }
            }
            self.drain_input(cx);
        }
        if on {
            self.show_attachment_notice(cx);
            if self.phase == Phase::Waiting {
                self.on_core(cx);
            } else {
                self.on_cli(cx);
            }
        }
    }

    /// A divider beside the pane is dragged, or let go of: its PTY's size
    /// goes at most every `io::HELD_GAP` meanwhile, and as it settles.
    pub(crate) fn hold_size(&self, on: bool) {
        self.io.hold(on);
    }

    /// Retry on the failed download's strip: the CLI's update pass, again.
    fn retry_cli(&mut self, cx: &mut Context<Self>) {
        let provider = self.spec.provider;
        self.models.status.update(cx, |v, cx| v.retry_cli(provider, cx));
    }

    /// What the pane says while it waits for its CLI, and whether that is a
    /// failure, which offers Retry.
    pub(crate) fn cli_wait(&self, cx: &App) -> Option<(String, bool)> {
        if self.phase != Phase::ForCli {
            return None;
        }
        let name = crate::workspace::provider_label(self.spec.provider);
        let status = self.cli(cx);
        let failed = status.and_then(|s| match (s.phase.as_str(), &s.error, &s.note) {
            ("error", Some(e), _) => Some(format!("Luna could not download {name}, which this chat runs: {e}")),
            ("error", None, _) => Some(format!("Luna could not download {name}, which this chat runs.")),
            ("idle", _, Some(note)) => Some(format!("Luna has not installed {name}, which this chat runs: {note}")),
            _ => None,
        });
        if let Some(failed) = failed {
            return Some((failed, true));
        }
        let far = match status.filter(|s| s.phase == "downloading") {
            Some(s) => match crate::status::percent(s.got, s.total) {
                Some(pct) => format!("{pct}% of {} MB", s.total.unwrap_or(0).div_ceil(1 << 20)),
                None if s.got > 0 => format!("{} MB so far", s.got >> 20),
                None => "starting".to_owned(),
            },
            None => "looking up its latest version".to_owned(),
        };
        Some((format!("Waiting for Luna to download {name} ({far}): the chat starts once it is in."), false))
    }

    /// Reattached to a running session: the backlog rebuilds scrollback,
    /// the modes as of its end are put back, and the CLI is asked to paint its
    /// screen again. The core numbers its output, so what came from the
    /// backlog's end on goes after, cut there: nothing twice, nothing missed,
    /// and a query in it answered once (`Parser::attach_at`). So does an
    /// escape the backlog ends inside of, whose rest is in that output. The
    /// replies go from here; keys and pastes wait for the modes (bracketed
    /// paste above all).
    fn replay_at(&mut self, asked: u64, mut replay: parser::Replay, end: u64, cx: &mut Context<Self>) {
        let unfinished = replay.backlog.split_off(parser::unfinished_escape(&replay.backlog));
        if !self.parser.attach_at(Some(replay), unfinished, end) {
            self.start_again("output was missed after the backlog", cx);
            return;
        }
        self.begin_attach(asked, cx);
        self.io.set_live(true);
        self.await_replay(asked, Some(end), cx);
    }

    /// `replay_at` from a core that does not number its output: the modes
    /// are asked for apart, and what came in since the start was asked is
    /// dropped (`Parser::attach`), as some of it is in the backlog already
    /// and the modes may be newer than the rest; the repaint draws the
    /// screen whole.
    fn replay(&mut self, asked: u64, backlog: String, cx: &mut Context<Self>) {
        self.begin_attach(asked, cx);
        let modes = self.scope.call(cmd::SESSION_MODES, json!({ "id": self.spec.id }));
        cx.spawn(async move |this, cx| {
            let modes = modes.await;
            let _ = this.update(cx, |this, cx| {
                if !this.attaching_now(asked, cx) {
                    return;
                }
                let Some(modes) = modes.ok().and_then(|v| v.as_str().map(str::to_owned)) else {
                    this.start_again("the session's modes could not be read", cx);
                    return;
                };
                this.parser.replay(parser::Replay {
                    backlog: backlog.into_bytes(),
                    modes,
                    alternate: None,
                    parts: Vec::new(),
                    fullscreen: this.spec.provider == Provider::Claude && this.login_scope.is_none(),
                });
                this.io.set_live(true);
                this.await_replay(asked, None, cx);
            });
        })
        .detach();
    }

    /// Start `asked` reattaches: the pane says so, takes no input until it
    /// is through (`replayed`), and starts over if it is not within
    /// `REATTACH_WAIT`.
    fn begin_attach(&mut self, asked: u64, cx: &mut Context<Self>) {
        self.attaching = Some(asked);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REATTACH_WAIT).await;
            let _ = this.update(cx, |this, cx| {
                if this.attaching_now(asked, cx) {
                    this.start_again("the reattach did not finish in time", cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether the reattach of start `asked` is still under way: not one
    /// the pane has left since (another start, the core gone, the session
    /// ended).
    fn attaching_now(&self, asked: u64, cx: &App) -> bool {
        self.attaching == Some(asked) && self.current(asked, cx) && matches!(self.phase, Phase::Live(_))
    }

    /// Once the parser has the replay and the modes, the reattach is through.
    fn await_replay(&mut self, asked: u64, end: Option<u64>, cx: &mut Context<Self>) {
        let parsed = self.parser.parsed();
        cx.spawn(async move |this, cx| {
            let _ = parsed.await;
            let _ = this.update(cx, |this, cx| this.replayed(asked, end, cx));
        })
        .detach();
    }

    /// The modes are parsed: input goes from here, a key read against the
    /// Term before that would have missed them; the CLI is asked to paint
    /// its screen again.
    fn replayed(&mut self, asked: u64, end: Option<u64>, cx: &mut Context<Self>) {
        if !self.attaching_now(asked, cx) {
            return;
        }
        self.attaching = None;
        self.io.set_typing(true);
        self.drain_input(cx);
        self.follow_theme(true, cx);
        self.nudge_repaint(end, cx);
        cx.notify();
    }

    /// Tells the program that the theme changed, if it asked to be told (mode
    /// 2031): once a change, and once as the pane has `attached` to a running
    /// session, since nobody could tell it of a change while no pane was
    /// there. Claude Code takes a report as a reason to ask for the colors
    /// again, and draws nothing when they are the same. With the mode off
    /// nothing goes: while an editor has the terminal, the report would be
    /// typed into it. A change made then is not made up for: Claude Code turns
    /// the mode on again after it, but asks for no colors.
    ///
    /// Each pane on a session reports for itself, and each answers the
    /// program's queries with its own colors. With two windows in different
    /// themes, which of them the program goes by is not defined.
    fn follow_theme(&mut self, attached: bool, cx: &App) {
        let dark = self.models.shell.read(cx).dark();
        // An attach under way reports at its end, by the modes it brings.
        if !matches!(self.phase, Phase::Live(_)) || self.attaching.is_some() || (!attached && self.theme_told == Some(dark)) {
            return;
        }
        let told = !self.parser.reports_theme() || self.io.reply(self.io.relay(), theme_report(dark));
        self.theme_told = told.then_some(dark);
    }

    /// Makes the CLI paint its screen again: it paints on input or on a
    /// resize only, so the PTY is made a row shorter and, later, the size the
    /// pane is at then (the page's `nudgeRepaint`).
    ///
    /// A CLI that comes to look only once both sizes are in sees no change and
    /// paints nothing. So the row goes back once the CLI has erased its screen
    /// for the row less: it has seen that size then, and the next is a change
    /// to it. An erase from before it saw it does as well: what follows is a
    /// whole screen, and the pane's was cleared before it.
    fn nudge_repaint(&mut self, end: Option<u64>, cx: &mut Context<Self>) {
        let Phase::Live(generation) = self.phase else { return };
        // Asked for before the row goes, so its answer cannot be missed.
        let erased = self.erases_on_resize().then(|| self.parser.erased());
        let (nudge, taken) = self.io.nudge(end.map(|offset| [generation, offset]));
        let what = format!("{} {}", self.spec.start, self.spec.id);
        self.nudge = cx.spawn(async move |_, cx| {
            let clock = cx.background_executor().clone();
            // Not before the pane is laid out, and the host has the row less.
            if taken.await.is_err() {
                return;
            }
            clock.timer(NUDGE).await;
            if let Some(erased) = erased
                && let Either::Right(_) = futures::future::select(erased, clock.timer(REPAINT_WAIT)).await
                && nudge.running()
            {
                log::warn!("{what}: reattached, but no full repaint seen within {REPAINT_WAIT:?}");
            }
        });
    }

    /// Whether the CLI answers a new size with an erase of the whole screen.
    /// Not while it has let go of the terminal (bracketed paste off), as for
    /// the person's editor, which may rightly leave it empty. Not in a Windows
    /// console, which paints the whole screen itself at every size, row by row.
    fn erases_on_resize(&self) -> bool {
        self.login_scope.is_none() && !self.scope.session_paths().windows() && self.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// `pty://exit` for this session.
    pub(crate) fn on_exit(&mut self, generation: u64, code: Option<u32>, sandbox_unavailable: bool, cx: &mut Context<Self>) {
        self.attachment_ended(generation, cx);
        self.exit_code = code;
        match self.phase {
            Phase::Starting => self.heard.push((generation, sandbox_unavailable)),
            Phase::Live(g) if g == generation => self.exited(sandbox_unavailable, cx),
            _ => {}
        }
    }

    /// Its own spawn exited: said in the pane, and the chat rests
    /// (`Workspace::on_exit`).
    fn exited(&mut self, sandbox_unavailable: bool, cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        self.cancel_attachment("session-ended");
        self.io.set_live(false);
        self.attaching = None;
        self.queue.clear();
        self.phase = Phase::Ended;
        if sandbox_unavailable && self.scope.session_paths().is_guest() && self.spec.provider == Provider::Codex {
            self.offer_full_access(cx);
            self.parser.notice(&format!("\r\n{}\r\n", crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE));
        }
        if self.exit_code.is_some_and(|code| code != 0)
            && self.spec.provider == Provider::Codex
            && self.spec.args["login"] == true
            && self.scope.session_paths().is_guest()
        {
            self.parser.notice_if_visible(
                "device code login is not enabled for this Codex server",
                "\r\nEnable device code login in your ChatGPT security settings,\r\n\
                 or ask your workspace admin. Then choose Sign in again.",
            );
        }
        self.parser.notice("\r\n\x1b[2m[session exited]\x1b[0m\r\n");
        let id = self.spec.id.clone();
        self.models.workspace.update(cx, |w, cx| w.on_exit(&id, cx));
        cx.emit(Exited { code: self.exit_code.take() });
        cx.notify();
    }

    /// `pty://input-refused` for this session: keys it did not take were not
    /// typed, and a keystroke's error comes back to nobody, so the pane says
    /// it, as the page does.
    pub(crate) fn on_refused(
        &mut self,
        waiting_kb: u64,
        closing: bool,
        power_canceled: bool,
        power_committed: bool,
        cx: &mut Context<Self>,
    ) {
        let said = if power_committed {
            "[The PC is shutting down. Keys were not delivered.]".to_owned()
        } else if power_canceled {
            "[Power-off cancellation requested by input. Type again.]".to_owned()
        } else if closing {
            "[Session closing. Keys were not delivered.]".to_owned()
        } else {
            format!("[keys not delivered: the session is not taking input, {waiting_kb} KB waiting]")
        };
        self.parser.notice(&format!("\r\n\x1b[31m{said}\x1b[0m\r\n"));
        cx.notify();
    }

    fn on_msgs(&mut self, batch: Vec<UiMsg>, window: &Window, cx: &mut Context<Self>) {
        let (mut redraw, mut gap) = (false, false);
        for msg in batch {
            match msg {
                UiMsg::Copy(permit, text) => self.copy_from_guest(permit, text, window, cx),
                // Of this start's attach, and the session runs.
                UiMsg::Gap(round) => gap |= round == self.round && matches!(self.phase, Phase::Live(_)),
                UiMsg::Wake => {
                    self.parser.took_wake();
                    #[cfg(feature = "shots")]
                    if let Some(b) = &self.bench {
                        b.borrow_mut().woke();
                    }
                    redraw = true;
                }
                // Answers to the program's queries: device attributes, modes,
                // the colors it paints over, the text area's size. The cursor
                // position query never gets here: the core answers it.
                UiMsg::Reply(event, cost, relay) => {
                    self.parser.took_reply(cost);
                    match event {
                        Event::PtyWrite(text) => {
                            self.io.reply(relay, &text);
                        }
                        Event::TextAreaSizeRequest(reply) => {
                            let g = self.geom.get();
                            let s = g.pty_size();
                            let ws = WindowSize {
                                num_lines: s.rows,
                                num_cols: s.cols,
                                cell_width: s.width / s.cols.max(1),
                                cell_height: s.height / s.rows.max(1),
                            };
                            self.io.reply(relay, &reply(ws));
                        }
                        Event::ColorRequest(index, reply) => {
                            let palette = self.palette(cx);
                            self.io.reply(relay, &reply(parser::answer_color(palette, &self.parser.term, index)));
                        }
                        _ => {}
                    }
                }
                UiMsg::ThemeQuery(cost, relay) => {
                    self.parser.took_reply(cost);
                    self.io.reply(relay, theme_report(self.models.shell.read(cx).dark()));
                }
            }
        }
        if gap {
            self.start_again("output was missed after the backlog", cx);
        } else if redraw && self.shown && !self.shows_parsed(window, cx) {
            cx.notify();
        }
    }

    /// Whether the screen shows what was parsed already. A key waiting for
    /// its output to be painted has it then. While it does not, a frame is
    /// owed, and what comes meanwhile is not compared: a flood of output would
    /// have the grid copied for each piece.
    fn shows_parsed(&self, window: &Window, cx: &App) -> bool {
        let mut drawn = self.drawn.borrow_mut();
        let focused = self.focus.is_focused(window);
        // The strip names the target of the link under the pointer, which can
        // change under the same text.
        let shows = !drawn.owed && self.link_cell_now(window).is_none() && drawn.shows(&self.parser.term.lock(), self.palette(cx), focused);
        drawn.owed = !shows;
        if shows {
            crate::diagnostics::keys::paint(crate::diagnostics::keys::frame(self.parser.route(), focused && window.is_window_active()));
        }
        shows
    }

    fn palette(&self, cx: &App) -> &'static colors::TermPalette {
        colors::TermPalette::of(self.models.shell.read(cx).dark())
    }

    fn mode(&self) -> TermMode {
        *self.parser.term.lock().mode()
    }

    /// Input for the session, from the IME or a drop: typed now, or, while a
    /// paste waits for the clipboard, after it; dropped while the session
    /// takes none.
    fn send_input(&mut self, text: &str, key: bool, cx: &mut Context<Self>) -> bool {
        self.cancel_osc_copy();
        if !self.accepts_input(cx) {
            return false;
        }
        if self.queue.is_empty() { self.type_in(text, key, cx) } else { self.enqueue(Queued::Input(text.to_owned(), key), cx) }
    }

    /// `q` behind the pastes still reading the clipboard, up to `QUEUE_MAX`:
    /// past it, dropped and said, once until the queue is empty again.
    fn enqueue(&mut self, q: Queued, cx: &mut Context<Self>) -> bool {
        if self.queue.is_empty() {
            self.queue_full = false;
        }
        if self.queue.len() >= QUEUE_MAX {
            if !self.queue_full {
                self.queue_full = true;
                let said = "[input dropped: too much typed while a paste waits]";
                self.parser.notice(&format!("\r\n\x1b[31m{said}\x1b[0m\r\n"));
                cx.notify();
            }
            return false;
        }
        self.queue.push_back(q);
        true
    }

    /// The modes keys are encoded by, as the program has them now.
    fn key_modes(&self) -> keys::Modes {
        let mode = self.mode();
        let windows_console = self.scope.session_paths().windows();
        keys::Modes {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            app_keypad: mode.contains(TermMode::APP_KEYPAD),
            newline: mode.contains(TermMode::LINE_FEED_NEW_LINE),
            windows_console,
            unix_chat: !windows_console && self.login_scope.is_none(),
        }
    }

    #[cfg(luna_test)]
    pub(crate) fn hold_parser_for_test(&self) {
        self.parser.mark(|| std::thread::sleep(Duration::from_secs(6)));
    }

    /// Input typed into the session: the view goes back to the bottom and a
    /// selection is dropped.
    fn type_in(&mut self, text: &str, key: bool, cx: &mut Context<Self>) -> bool {
        self.type_in_as(text, key, false, cx)
    }

    fn type_key(&mut self, key: &keys::Key, cx: &mut Context<Self>) {
        let modes = self.key_modes();
        if let Some(bytes) = keys::encode(key, modes) {
            if modes.requests_undo(&bytes) {
                self.type_in_as("", true, true, cx);
            } else {
                self.type_in(&String::from_utf8_lossy(&bytes), true, cx);
            }
        }
    }

    fn type_in_as(&mut self, text: &str, key: bool, undo: bool, cx: &mut Context<Self>) -> bool {
        let changed = self.follow_input();
        let trace = (key && self.shown).then(|| (self.parser.route(), !matches!(self.scope.target(), crate::identity::Target::ThisPc)));
        let sent = if undo { self.io.write_undo(trace) } else { self.io.write_timed(text, trace) };
        if changed {
            cx.notify();
        }
        sent
    }

    fn follow_input(&self) -> bool {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::TerminalLock);
        let mut term = self.parser.term.lock();
        let scrolled = term.grid().display_offset() != 0;
        if scrolled {
            term.scroll_display(Scroll::Bottom);
        }
        term.selection.take().is_some() || scrolled
    }

    /// Focus in and out, to a program that asked for them (mode 1004), each
    /// as a write of its own: the core tells such a write from a person's
    /// keys (docs/cli-compatibility.md, 2.1.325).
    fn report_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !focused {
            self.cancel_osc_copy();
            crate::diagnostics::keys::detach(self.parser.route(), "left-pane");
        }
        if self.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.io.write(if focused { "\x1b[I" } else { "\x1b[O" });
        }
        cx.notify();
    }

    // A deferred focus restoration or a stale input handler must never
    // send a key, IME commit or paste into another visible pane.
    fn accepts_input(&self, cx: &App) -> bool {
        if !self.io.takes_input() {
            return false;
        }
        if self.login_scope.is_some() {
            return true;
        }
        let ws = self.models.workspace.read(cx);
        ws.boards(cx).home_chat() == Some(&ws.place(&self.spec.id, cx))
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let _input = crate::diagnostics::keys::input_time();
        if self.take_key(ev, Some(window), cx) {
            cx.stop_propagation();
        }
    }

    /// A key typed while the peek's frame had the keyboard (board.rs): the
    /// keyboard comes here, and the key is taken as if typed here, text and
    /// all.
    pub(crate) fn forward_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        if !self.take_key(ev, None, cx)
            && let Some(text) = ev.keystroke.key_char.as_deref().filter(|_| !ev.keystroke.modifiers.control)
        {
            self.send_input(text, true, cx);
        }
    }

    /// A key the terminal sends, sent: false for one it leaves to others
    /// (text, which comes through the IME, or one it has no encoding for).
    fn take_key(&mut self, ev: &KeyDownEvent, window: Option<&Window>, cx: &mut Context<Self>) -> bool {
        let selected = self.cli_selection && mouse::reporting(self.mode());
        self.cancel_osc_copy();
        let ks = &ev.keystroke;
        if !ev.prefer_character_input && is_paste_key(ks) {
            if !ev.is_held || !self.scope.session_paths().is_guest() {
                self.paste_from_clipboard(cx);
            }
            return true;
        }
        if ks.modifiers.platform || ks.modifiers.function {
            return false;
        }
        let mods = Mods { shift: ks.modifiers.shift, alt: ks.modifiers.alt, ctrl: ks.modifiers.control };
        // Shift+PageUp/PageDown page through the scrollback, never the PTY.
        if mods == (Mods { shift: true, ..Mods::NONE }) && matches!(ks.key.as_str(), "pageup" | "pagedown") {
            let scroll = if ks.key == "pageup" { Scroll::PageUp } else { Scroll::PageDown };
            let moved = {
                let mut term = self.parser.term.lock();
                let before = term.grid().display_offset();
                term.scroll_display(scroll);
                term.grid().display_offset() != before
            };
            if moved {
                cx.notify();
            }
            return true;
        }
        let key = keys::Key { key: &ks.key, key_char: ks.key_char.as_deref(), mods, prefer_text: ev.prefer_character_input };
        // Whether it is a key the terminal sends at all, whatever the modes.
        if keys::encode(&key, keys::Modes::default()).is_none() {
            return false;
        }
        // Encoded only by modes known: while the session takes no input (a
        // reattach before its modes are parsed) the key goes nowhere, and
        // behind a paste it waits as a key, encoded as it goes.
        if !self.accepts_input(cx) {
            return true;
        }
        if !self.queue.is_empty() {
            self.enqueue(Queued::Key(HeldKey::of(&key)), cx);
        } else if let Some(bytes) = keys::encode(&key, self.key_modes()) {
            if self.key_modes().requests_undo(&bytes) {
                self.type_in_as("", true, true, cx);
            } else {
                let copy = selected
                    && !ev.is_held
                    && !ev.prefer_character_input
                    && mods == (Mods { ctrl: true, ..Mods::NONE })
                    // Codex copies the selection on Ctrl+C, its reply on Ctrl+O.
                    && match self.spec.provider {
                        Provider::Claude => ks.key == "c",
                        Provider::Codex => matches!(ks.key.as_str(), "c" | "o"),
                    }
                    && window.is_some_and(|window| self.can_osc_copy(window, cx));
                if copy {
                    self.parser.arm_copy();
                }
                if !self.type_in(&String::from_utf8_lossy(&bytes), true, cx) && copy {
                    self.cancel_osc_copy();
                }
            }
        }
        true
    }

    /// The selection's text, if there is any.
    fn selection(&self) -> Option<String> {
        copied::text(&self.parser.term.lock()).filter(|t| !t.is_empty())
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        self.copy_selection(cx);
    }

    /// Luna's own selection copied and cleared; false where there is none.
    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selection() else { return false };
        self.write_clipboard(text, cx);
        self.parser.term.lock().selection = None;
        cx.notify();
        true
    }

    /// `text`, a selection of the pane's own, onto the host's clipboard, off
    /// the window's thread. Rows of a screen the CLI draws are said to be
    /// that once they are there.
    fn write_clipboard(&self, text: String, cx: &mut Context<Self>) {
        self.parser.cancel_copy();
        // A sign-in pane names no other way: an environment's takes no copy
        // of the CLI's.
        let rows = copied::rows(&text, self.mode()).filter(|_| self.login_scope.is_none());
        let drawn = rows.map(|rows| (rows, self.copies_on_select()));
        let written = self.scope.write_clipboard_text(text);
        cx.spawn(async move |this, cx| {
            if let Err(e) = written.await {
                log::warn!("copy: {e}");
            } else if let Some((rows, copies)) = drawn {
                let said = copied::notice(rows, copies.await);
                let _ = this.update(cx, |pane, cx| pane.say_copied(said, cx));
            }
        })
        .detach();
    }

    /// `copied::copies_on_select` of this pane's chat, as its core tells it.
    fn copies_on_select(&self) -> impl Future<Output = Option<bool>> + use<> {
        let provider = self.spec.provider;
        let started = self.scope.call(cmd::SESSION_PROPERTIES, json!({ "id": self.spec.id }));
        let today = self.scope.call(crate::panels::cmd::COPY_ON_SELECT, json!({}));
        async move {
            let started = started.await.ok().and_then(|v| serde_json::from_value::<Option<crate::dto::SessionProperties>>(v).ok()?);
            let today = today.await.ok();
            let started = started.and_then(|chat| chat.launch?.copies_on_select());
            copied::copies_on_select(provider, started, today.as_ref().and_then(Value::as_str))
        }
    }

    /// `said` of a copy in the pane's strip, for a few seconds.
    fn say_copied(&mut self, said: String, cx: &mut Context<Self>) {
        let dismiss = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |pane, cx| {
                pane.copy_hint = None;
                cx.notify();
            });
        });
        self.copy_hint = Some((said, dismiss));
        cx.notify();
    }

    fn can_osc_copy(&self, window: &Window, cx: &App) -> bool {
        self.shown
            && self.login_scope.is_none()
            && self.scope.session_paths().is_guest()
            && window.is_window_active()
            && self.focus.is_focused(window)
            && self.accepts_input(cx)
    }

    /// A button pressed or the wheel turned anywhere in the window: whatever
    /// comes next is no longer straight after the selection. The pane's own
    /// handlers run after this and start from nothing.
    fn gesture_in_window(&mut self) {
        self.cancel_osc_copy();
    }

    /// The pointer moved with a button held, anywhere in the window and
    /// whether or not the CLI asks for it. A press in this pane has taken a
    /// selection's evidence back already, so with any left the button is held
    /// since somewhere else.
    fn dragged_in_window(&mut self) {
        if self.cli_selection {
            self.cancel_osc_copy();
        }
    }

    fn cancel_osc_copy(&mut self) {
        self.parser.cancel_copy();
        self.reported_selection = None;
        self.cli_selection = false;
    }

    fn copy_from_guest(&self, permit: osc_copy::Permit, text: String, window: &Window, cx: &mut Context<Self>) {
        if !permit.valid_at(Instant::now()) || !self.can_osc_copy(window, cx) {
            return;
        }
        // Focus-out notifications are delivered at draw time. The desktop
        // worker obtains a short-lived focus observation before opening the
        // clipboard. Publication itself must use a nonblocking guard.
        let (check, mut checks) = futures::channel::mpsc::unbounded::<oneshot::Sender<Option<Instant>>>();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(answer) = checks.next().await {
                let allowed = cx
                    .update(|window, cx| this.upgrade().filter(|pane| pane.read(cx).can_osc_copy(window, cx)).map(|_| Instant::now()))
                    .ok()
                    .flatten();
                let _ = answer.send(allowed);
            }
        })
        .detach();
        let background = cx.background_executor().clone();
        let scope = self.scope.clone();
        #[cfg(windows)]
        let hwnd = crate::desktop::hwnd(window).map(|hwnd| hwnd.0 as isize);
        let allowed = Box::new(move || -> Pending<Option<ClipboardGuard>> {
            if !permit.valid_at(Instant::now()) {
                return Box::pin(async { Ok(None) });
            }
            let (answer, response) = oneshot::channel();
            if check.unbounded_send(answer).is_err() {
                return Box::pin(async { Ok(None) });
            }
            let timeout = Box::pin(background.timer(permit.remaining()));
            let permit = permit.clone();
            let scope = scope.clone();
            Box::pin(async move {
                let Either::Left((Ok(Some(observed)), _)) = futures::future::select(response, timeout).await else { return Ok(None) };
                if scope.ensure_current().is_err() {
                    return Ok(None);
                }
                let guard: ClipboardGuard = Box::new(move || {
                    #[cfg(windows)]
                    if hwnd.is_some_and(|hwnd| {
                        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
                        // SAFETY: this reads the current HWND without changing focus.
                        (unsafe { GetForegroundWindow() }).0 as isize != hwnd
                    }) {
                        return false;
                    }
                    permit.can_publish(observed, Instant::now())
                });
                Ok(guard().then_some(guard))
            })
        });
        let summary = osc_copy::summary(&text);
        let written = self.models.host.write_clipboard_text_if(text, allowed);
        cx.spawn(async move |this, cx| {
            if written.await == Ok(true) {
                let _ = this.update(cx, |pane, cx| pane.say_copied(summary, cx));
            }
        })
        .detach();
    }

    /// Ctrl+C: a selection is copied and cleared, as in any Windows terminal;
    /// with none it goes on to the session as ^C.
    fn copy_or_interrupt(&mut self, _: &CopyOrInterrupt, _window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.cancel_osc_copy();
        } else {
            cx.propagate();
        }
    }

    /// What the host's clipboard holds, read off the window's thread, typed
    /// in once it is there; what is typed meanwhile waits behind it. A read
    /// not back within `CLIPBOARD_WAIT` is given up on: its answer, if it
    /// ever comes, is dropped with it.
    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        self.paste_from_clipboard(cx);
    }

    fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        if !self.accepts_input(cx) {
            return;
        }
        self.pastes += 1;
        let id = self.pastes;
        let guest = self.scope.session_paths().is_guest();
        let lock = (guest && self.login_scope.is_none()).then(|| cx.default_global::<attachment::ClipboardRead>().0.clone());
        let guest_busy = lock.as_ref().map(|lock| lock.get() || self.attachment_running());
        if !self.enqueue(Queued::Paste { id, clip: None, guest_busy }, cx) {
            return;
        }
        let held = lock.filter(|_| guest_busy == Some(false));
        if let Some(lock) = &held {
            lock.set(true);
        }
        let read =
            if let Some(busy) = guest_busy { self.models.host.read_attachment_clipboard(!busy) } else { self.models.host.read_clipboard() };
        let timer = Box::pin(cx.background_executor().timer(CLIPBOARD_WAIT));
        cx.spawn(async move |this, cx| {
            let (clip, error, late) = match futures::future::select(read, timer).await {
                Either::Left((Ok(clip), _)) => (Some(Some(clip)), None, None),
                Either::Left((Err(error), _)) => (Some(None), Some(error), None),
                Either::Right(((), read)) => (None, None, Some(read)),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(error) = error {
                    if guest && this.queue.iter().any(|q| matches!(q, Queued::Paste { id: n, guest_busy: Some(_), .. } if *n == id)) {
                        crate::diagnostics::report("attachment-failed", "clipboard", 1);
                        this.attachment_error(error, cx);
                    } else {
                        log::warn!("paste: {error}");
                    }
                }
                this.pasted(id, clip, cx);
            });
            if let Some(lock) = held {
                if let Some(read) = late {
                    let _ = read.await;
                }
                lock.set(false);
            }
        })
        .detach();
    }

    /// Paste `id`'s clipboard is read (Some(None): it could not be, and the
    /// paste types nothing; None: it was not read in time, and the pane says
    /// so): it, and what waited behind it up to the next paste still
    /// reading, are typed in order, keys encoded by the modes the program
    /// has now. A paste from before the session's last start is gone from
    /// the queue, and types nothing.
    fn pasted(&mut self, id: u64, read: Option<Option<Clip>>, cx: &mut Context<Self>) {
        let Some(slot) = self.queue.iter_mut().find_map(|q| match q {
            Queued::Paste { id: n, clip, .. } if *n == id => Some(clip),
            _ => None,
        }) else {
            return;
        };
        let late = read.is_none();
        *slot = Some(read.flatten());
        if late {
            let said = format!("[paste dropped: the clipboard did not answer in {} s]", CLIPBOARD_WAIT.as_secs());
            self.parser.notice(&format!("\r\n\x1b[31m{said}\x1b[0m\r\n"));
            cx.notify();
        }
        self.drain_input(cx);
    }

    fn drain_input(&mut self, cx: &mut Context<Self>) {
        while self.queue.front().is_some_and(|q| match q {
            Queued::Paste { clip: None, .. } | Queued::Attachment(None) => false,
            Queued::Attachment(Some(_)) => self.io.takes_input(),
            _ => true,
        }) {
            self.cancel_osc_copy();
            match self.queue.pop_front() {
                Some(Queued::Paste { clip: Some(Some(clip)), guest_busy, .. }) => match (clip, guest_busy) {
                    (Clip::Files(paths), Some(busy)) => {
                        self.start_attachment(attachment::Source::Files(paths), busy, cx);
                    }
                    (Clip::Png(png), Some(busy)) => {
                        self.start_attachment(attachment::Source::Picture(png), busy, cx);
                    }
                    (Clip::Image, Some(true)) => self.attachment_busy(cx),
                    (clip, _) => {
                        if let Some(text) = self.clip_text(clip) {
                            self.type_in(&text, false, cx);
                        }
                    }
                },
                Some(Queued::Input(text, key)) => {
                    self.type_in(&text, key, cx);
                }
                Some(Queued::Key(key)) => {
                    self.type_key(&key.key(), cx);
                }
                Some(Queued::Attachment(Some(paths))) => self.paste_attachment(paths, cx),
                _ => {}
            }
        }
    }

    /// What a paste of `clip` types. Text and files as a paste; anything else
    /// (an image, or nothing the window reads, which may be a bitmap in a
    /// format it does not know) the CLI's own image-paste key, which reads the
    /// clipboard itself: the page presses it with no text and no file on the
    /// clipboard.
    fn clip_text(&self, clip: Clip) -> Option<String> {
        let target = self.models.host.session_paths();
        match clip {
            Clip::Text(text) => Some(self.paste_framed(&text)),
            Clip::Files(paths) if !target.is_guest() => {
                paste::paths_text(&paths, Quoting::for_target(target)).map(|t| self.paste_framed(&t))
            }
            Clip::Image | Clip::Empty if !target.is_guest() => Some(self.spec.provider.image_key().to_owned()),
            _ => None,
        }
    }

    fn paste_framed(&self, text: &str) -> String {
        keys::paste(text, self.mode().contains(TermMode::BRACKETED_PASTE))
    }

    /// Files dropped: their paths, quoted, as a paste, after any paste still
    /// reading the clipboard.
    fn paste_paths(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        let target = self.models.host.session_paths();
        if target.is_guest() {
            self.start_attachment(attachment::Source::Files(paths.to_vec()), false, cx);
        } else if let Some(text) = paste::paths_text(paths, Quoting::for_target(target)) {
            let framed = self.paste_framed(&text);
            self.send_input(&framed, false, cx);
        }
    }

    /// Files dragged from outside the window moved: kept while they are
    /// over the pane, for the drop (`drag_released`). Not gpui's `on_drop`:
    /// a drop from outside counts as no mouse input, so after a key press
    /// gpui takes the pane for not hovered and drops nothing.
    fn drag_moved(&mut self, e: &DragMoveEvent<ExternalPaths>, _window: &mut Window, cx: &mut Context<Self>) {
        let over = e.bounds.contains(&e.event.position).then(|| e.drag(cx).paths().to_vec());
        if over != self.dragging {
            self.dragging = over;
            cx.notify();
        }
    }

    /// The left button came up anywhere in the window (element.rs): files
    /// dragged over the pane and let go `inside` it are typed in.
    pub(crate) fn drag_released(&mut self, inside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(paths) = self.dragging.take() else { return };
        if inside && self.io.takes_input() {
            self.focus(window, cx);
            self.paste_paths(&paths, cx);
        }
        cx.notify();
    }

    /// The viewport cell under `pos` (column, row) and which half of it.
    fn cell_at(&self, pos: Point<Pixels>) -> Option<(usize, usize, Side)> {
        let g = self.geom.get();
        if g.cols == 0 || g.rows == 0 {
            return None;
        }
        let x = ((pos.x - g.origin.x) / g.cell_w).max(0.0);
        let y = ((pos.y - g.origin.y) / g.line_h).max(0.0);
        let col = (x as usize).min(g.cols - 1);
        let row = (y as usize).min(g.rows - 1);
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        Some((col, row, side))
    }

    fn grid_point(&self, col: usize, row: usize) -> GridPoint {
        let offset = self.parser.term.lock().grid().display_offset() as i32;
        GridPoint::new(Line(row as i32 - offset), Column(col))
    }

    fn start_folder(models: &Models, spec: &SessionSpec, cx: &App) -> String {
        let ws = models.workspace.read(cx);
        ws.state
            .find(&spec.id)
            .and_then(|chat| chat.worktree_path.as_deref())
            .filter(|p| !p.is_empty())
            .or_else(|| spec.args.get("folder").and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned()
    }

    /// The cell under the pointer while the link modifier is held.
    fn link_cell_now(&self, window: &Window) -> Option<(usize, usize)> {
        links::modifier(window.modifiers()).then(|| self.geom.get().link_cell(window.mouse_position())).flatten()
    }

    pub(crate) fn link_pointer_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let cell = self.link_cell_now(window);
        if self.link_cell != cell {
            self.link_cell = cell;
            self.link_preview_scroll = None;
            cx.notify();
        }
    }

    fn file_at(&self, pos: Point<Pixels>, mods: gpui::Modifiers) -> Option<links::Link> {
        if !links::modifier(mods) {
            return None;
        }
        let (col, row) = self.geom.get().link_cell(pos)?;
        self.file_in_grid(&self.parser.term.lock(), col, row)
    }

    fn file_in_grid(&self, term: &alacritty_terminal::term::Term<parser::Listener>, col: usize, row: usize) -> Option<links::Link> {
        let truncated = self.parser.history_truncated.load(std::sync::atomic::Ordering::Relaxed);
        links::at(term, col, row, &self.link_start_folder, truncated, self.models.host.session_paths().windows())
    }

    fn link_preview_offset(&self, link: &links::Link) -> usize {
        self.link_preview_scroll.as_ref().filter(|(scrolled, _)| scrolled == link).map_or(0, |(_, offset)| *offset)
    }

    fn report(&self, button: mouse::Button, action: mouse::Action, mods: Mods, col: usize, row: usize) -> bool {
        mouse::encode(self.mode(), button, action, mods, col, row).is_some_and(|text| self.io.write(&text))
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        self.focus(window, cx);
        if ev.button == MouseButton::Left
            && let Some(link) = self.file_at(ev.position, ev.modifiers)
        {
            self.pressed_link = Some(link);
            cx.stop_propagation();
            return;
        }
        let Some((col, row, side)) = self.cell_at(ev.position) else { return };
        let mods = mods_of(&ev.modifiers);
        // Shift bypasses the program's mouse mode, for selecting.
        if mouse::reporting(self.mode()) && !ev.modifiers.shift {
            let Some((i, button)) = button_index(ev.button) else { return };
            let sent = self.report(button, mouse::Action::Press, mods, col, row);
            if button == mouse::Button::Left && self.scope.session_paths().is_guest() {
                self.reported_selection =
                    sent.then_some(ReportedSelection { start: (col, row), multiple_click: ev.click_count > 1, dragged: false });
            }
            self.pressed[i] = true;
            self.last_cell = Some((col, row));
            return;
        }
        if ev.button == MouseButton::Left {
            let ty = match ev.click_count {
                2 => SelectionType::Semantic,
                n if n >= 3 => SelectionType::Lines,
                _ => SelectionType::Simple,
            };
            let point = self.grid_point(col, row);
            self.parser.term.lock().selection = Some(Selection::new(ty, point, side));
            self.selecting = true;
            cx.notify();
        }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.link_pointer_changed(window, cx);
        let Some((col, row, side)) = self.cell_at(ev.position) else { return };
        let mode = self.mode();
        if mouse::reporting(mode) && !ev.modifiers.shift {
            // Motion reports the first button held (xterm's order), or none.
            let held = [mouse::Button::Left, mouse::Button::Middle, mouse::Button::Right]
                .into_iter()
                .zip(self.pressed)
                .find_map(|(b, down)| down.then_some(b));
            if self.last_cell != Some((col, row)) && mouse::wants(mode, mouse::Action::Motion, held.is_some()) {
                let button = held.unwrap_or(mouse::Button::None);
                if self.report(button, mouse::Action::Motion, mods_of(&ev.modifiers), col, row)
                    && button == mouse::Button::Left
                    && let Some(selection) = self.reported_selection.as_mut()
                {
                    selection.dragged = selection.start != (col, row);
                }
                self.last_cell = Some((col, row));
            }
            return;
        }
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let point = self.grid_point(col, row);
            if let Some(sel) = self.parser.term.lock().selection.as_mut() {
                sel.update(point, side);
            }
            cx.notify();
        }
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.button == MouseButton::Left
            && let Some(pressed) = self.pressed_link.take()
        {
            if self.file_at(ev.position, ev.modifiers).as_ref() == Some(&pressed) {
                self.models.viewer.update(cx, |viewer, cx| viewer.open(pressed.path, pressed.line, window, cx));
            }
            cx.stop_propagation();
            return;
        }
        if let Some((i, button)) = button_index(ev.button).filter(|&(i, _)| self.pressed[i]) {
            self.pressed[i] = false;
            // Released outside the grid: reported at the last cell reported,
            // or the program is left with a button held down. (Mouse mode
            // turned off since the press: encode drops what was not asked for.)
            let cell = self.cell_at(ev.position).map(|(col, row, _)| (col, row)).or(self.last_cell);
            if let Some((col, row)) = cell {
                let copy = button == mouse::Button::Left
                    && self
                        .reported_selection
                        .take()
                        .is_some_and(|selection| selection.multiple_click || (selection.dragged && selection.start != (col, row)))
                    && !ev.modifiers.shift
                    && mouse::reporting(self.mode())
                    && self.can_osc_copy(window, cx);
                if copy {
                    self.parser.arm_copy();
                }
                let sent = self.report(button, mouse::Action::Release, mods_of(&ev.modifiers), col, row);
                if copy {
                    if sent {
                        self.cli_selection = true;
                    } else {
                        self.cancel_osc_copy();
                    }
                }
            }
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        if self.selecting {
            self.selecting = false;
            let mut term = self.parser.term.lock();
            if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
                term.selection = None;
            }
            drop(term);
            cx.notify();
        }
    }

    fn scroll_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_osc_copy();
        let g = self.geom.get();
        if g.line_h <= px(0.) {
            return;
        }
        self.scroll_acc += ev.delta.pixel_delta(g.line_h).y / g.line_h;
        let lines = self.scroll_acc.trunc() as i32;
        self.scroll_acc -= lines as f32;
        if lines == 0 {
            return;
        }
        if let Some((_, row)) = g.link_cell(ev.position)
            && let Some(link) = self.file_at(ev.position, ev.modifiers)
        {
            let (cols, rows) = g.link_preview_size(row);
            let max = link.preview_text().len().div_ceil(cols).saturating_sub(rows);
            if max > 0 {
                let offset = self.link_preview_offset(&link).saturating_add_signed(-(lines as isize)).min(max);
                self.link_preview_scroll = Some((link, offset));
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        let mode = self.mode();
        let shift = ev.modifiers.shift;
        if mouse::reporting(mode) && !shift {
            if let Some((col, row, _)) = self.cell_at(ev.position) {
                let button = if lines > 0 { mouse::Button::WheelUp } else { mouse::Button::WheelDown };
                for _ in 0..lines.unsigned_abs() {
                    self.report(button, mouse::Action::Press, mods_of(&ev.modifiers), col, row);
                }
            }
        } else if !shift && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            // A full-screen program without mouse mode gets the wheel as
            // arrows (mode 1007).
            let app = mode.contains(TermMode::APP_CURSOR);
            let key = match (lines > 0, app) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1b[A",
                (false, true) => "\x1bOB",
                (false, false) => "\x1b[B",
            };
            self.io.write(&key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.parser.term.lock().scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }

    /// What the pane's strip says of a copy just made, for the driver.
    #[cfg(any(test, luna_test))]
    pub(crate) fn copy_said(&self) -> Option<&str> {
        self.copy_hint.as_ref().map(|(said, _)| said.as_str())
    }

    /// What the pane says over its grid while it waits: never a failure.
    pub(crate) fn waiting(&self, cx: &App) -> Option<&'static str> {
        let core = self.models.core.read(cx);
        match (self.phase, core.link().state) {
            (Phase::Waiting, _) if self.models.host.session_paths().is_guest() => {
                Some("No connection. Input is blocked until Luna reconnects to this environment.")
            }
            (Phase::Waiting, LinkState::Starting) if core.was_up() => {
                Some("Waiting for Luna's core: it is being replaced. The session resumes in the new one.")
            }
            (Phase::Waiting, LinkState::Starting) => Some("Waiting for Luna's core: the session starts once it is up."),
            (Phase::Waiting, _) => Some("Waiting for Luna's core: the session starts once it runs again."),
            (Phase::Starting, _) => Some("Starting the session..."),
            (Phase::Live(_), _) if self.attaching.is_some() => Some("Reattaching to the session..."),
            _ => None,
        }
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn parser(&self) -> &Parser {
        &self.parser
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn geom(&self) -> Geom {
        self.geom.get()
    }

    #[cfg(test)]
    pub(crate) fn marked_text(&self) -> Option<&str> {
        self.marked.as_ref().map(|m| m.text.as_str())
    }
}

/// The parser's messages to the pane, `UI_BATCH` at most in one update of
/// it; after a full one the rest of the window's thread (input, frames)
/// runs before the next.
async fn pump(this: gpui::WeakEntity<TermPane>, mut rx: UnboundedReceiver<UiMsg>, cx: &mut gpui::AsyncWindowContext) {
    while let Some(first) = rx.next().await {
        let mut batch = vec![first];
        while batch.len() < UI_BATCH
            && let Ok(more) = rx.try_recv()
        {
            batch.push(more);
        }
        let full = batch.len() >= UI_BATCH;
        if !matches!(cx.update(|window, cx| this.update(cx, |view, cx| view.on_msgs(batch, window, cx))), Ok(Ok(()))) {
            break;
        }
        if full {
            crate::YieldNow(false).await;
        }
    }
}

/// A size the host refused (io.rs), sent again `RESIZE_RETRY` later, as long
/// as the session runs and the host still lacks it.
async fn retry_sizes(this: gpui::WeakEntity<TermPane>, mut rx: UnboundedReceiver<Option<u64>>, cx: &mut gpui::AsyncApp) {
    while let Some(mut relay) = rx.next().await {
        cx.background_executor().timer(RESIZE_RETRY).await;
        while let Ok(next) = rx.try_recv() {
            relay = next;
        }
        if this
            .update(cx, |view, cx| {
                if view.io.relay() == relay {
                    view.io.retry_size(cx.background_executor().now());
                }
            })
            .is_err()
        {
            break;
        }
    }
}

/// Dark or light, as a terminal reports it (`CSI ? 997 ; 1 n`, `; 2 n`).
fn theme_report(dark: bool) -> &'static str {
    if dark { "\x1b[?997;1n" } else { "\x1b[?997;2n" }
}

fn button_index(b: MouseButton) -> Option<(usize, mouse::Button)> {
    match b {
        MouseButton::Left => Some((0, mouse::Button::Left)),
        MouseButton::Middle => Some((1, mouse::Button::Middle)),
        MouseButton::Right => Some((2, mouse::Button::Right)),
        _ => None,
    }
}

fn mods_of(m: &gpui::Modifiers) -> Mods {
    Mods { shift: m.shift, alt: m.alt, ctrl: m.control }
}

/// The approval a Codex chat started with `args` runs with, in Codex's words
/// and where it is from: the one picked, the one saved with the conversation
/// it resumes, or what the files say (`said`: None before they were asked,
/// `Some(None)` where there was no answer). None: the files are to be asked.
fn retry_approval(args: &Value, said: Option<Option<CodexDefaults>>) -> Option<String> {
    if let Some(picked) = args["approval"].as_str().filter(|a| !a.is_empty()) {
        return Some(format!("approval_policy {picked}, picked for this chat"));
    }
    if args["resume"].is_string() {
        return Some("the approval_policy saved with its conversation".into());
    }
    Some(match said? {
        Some(CodexDefaults { unread: Some(file), .. }) => format!("an approval_policy Luna does not know: it cannot read {file}"),
        Some(CodexDefaults { approval: Some(s), .. }) => {
            format!("approval_policy {}, from {}", s.value, choice::source(Provider::Codex, &s.source))
        }
        Some(_) => "Codex's own approval_policy, as none is set".into(),
        None => "an approval_policy Luna does not know".into(),
    })
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte offset of the first character that starts at or after UTF-16
/// offset `u` in `s` (an offset inside a surrogate pair rounds forward).
fn utf8_at(s: &str, u: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= u {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

/// The byte offset of the last character that starts at or before UTF-16
/// offset `u` (an offset inside a surrogate pair rounds back).
fn utf8_floor(s: &str, u: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if u < n {
            return i;
        }
    }
    s.len()
}

/// The UTF-16 offset of byte offset `b` (a character boundary) in `s`.
fn utf16_of(s: &str, b: usize) -> usize {
    s[..b].encode_utf16().count()
}

impl Focusable for TermPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TermPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderTerminal);
        #[cfg(feature = "shots")]
        let _part = bench::frames::part(bench::frames::Part::Render);
        self.renders += 1;
        #[cfg(feature = "shots")]
        if let Some(b) = &self.bench {
            b.borrow_mut().render_start(Instant::now());
        }
        let shell = self.models.shell.read(cx).palette();
        let palette = self.palette(cx);
        let attachment = self.attachment_strip(cx);
        let strip =
            self.waiting(cx).map(str::to_owned).or_else(|| self.copy_hint.as_ref().map(|(summary, _)| summary.clone())).map(|said| {
                div()
                    .id("term-waiting")
                    .selector(|| "term-waiting".into())
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .px(u(8.))
                    .py(u(2.))
                    .bg(shell.info)
                    .text_color(shell.on_status)
                    .border_b_1()
                    .border_color(shell.frame)
                    .child(SharedString::from(said))
            });
        // Waiting for the CLI's first download, or told it failed, with Retry.
        let for_cli = self.cli_wait(cx).map(|(said, failed)| {
            let retry = failed.then(|| {
                div()
                    .id("term-cli-retry")
                    .selector(|| "term-cli-retry".into())
                    .flex_none()
                    .on_click(cx.listener(|this, _, _, cx| this.retry_cli(cx)))
                    .child(crate::kit::face(&shell, "Retry"))
            });
            div()
                .id("term-cli-wait")
                .selector(|| "term-cli-wait".into())
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .flex()
                .items_center()
                .gap(u(8.))
                .px(u(8.))
                .py(u(2.))
                .bg(if failed { shell.error } else { shell.info })
                .text_color(shell.on_status)
                .border_b_1()
                .border_color(shell.frame)
                .child(div().flex_1().min_w_0().child(SharedString::from(said)))
                .children(retry)
        });
        let frame = if self.dragging.is_some() { shell.attention } else { colors::hsla(palette.bg) };
        let terminal = div()
            .id("terminal")
            .selector(|| "terminal".into())
            .relative()
            .size_full()
            .p(u(4.))
            .bg(colors::hsla(palette.bg))
            .border_2()
            .border_color(frame)
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::copy_or_interrupt))
            .on_action(cx.listener(Self::paste))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_hover(cx.listener(|this, over: &bool, window, cx| {
                if *over {
                    this.link_pointer_changed(window, cx);
                } else if this.link_cell.take().is_some() {
                    this.link_preview_scroll = None;
                    cx.notify();
                }
            }))
            .on_modifiers_changed(cx.listener(|this, _, window, cx| this.link_pointer_changed(window, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll_wheel))
            // Files from outside the window; a drag of the window's own
            // things (a chat, a pane) is not taken here.
            .on_drag_move(cx.listener(Self::drag_moved))
            .child(TermElement {
                view: cx.entity(),
                term: self.parser.term.clone(),
                io: self.io.clone(),
                geom: self.geom.clone(),
                metrics: self.metrics.clone(),
                focus: self.focus.clone(),
                marked: self.marked.as_ref().map(|m| m.text.clone()),
                font_size: FONT_SIZE * crate::scale::current(),
                palette,
                drawn: self.drawn.clone(),
                #[cfg(feature = "shots")]
                bench: self.bench.clone(),
            })
            .children(strip)
            .children(for_cli)
            .when(self.sandbox_refused && self.phase == Phase::Ended, |term| {
                let with = self.retry_with.as_deref().unwrap_or("an approval_policy Luna is reading");
                term.child(
                    div()
                        .id("term-sandbox")
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .px(u(8.))
                        .py(u(2.))
                        .bg(shell.info)
                        .text_color(shell.on_status)
                        .border_t_1()
                        .border_color(shell.frame)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(format!("Retrying changes only the sandbox. With it goes {with}."))),
                        )
                        .child(
                            div()
                                .id("term-sandbox-retry")
                                .selector(|| "term-sandbox-retry".into())
                                .flex_none()
                                .on_click(cx.listener(|this, _, _, cx| this.retry_full_access(cx)))
                                .child(crate::kit::face(&shell, "Retry with danger-full-access")),
                        ),
                )
            });
        // The transfer buttons sit over the terminal without sending
        // mouse presses into the CLI beneath them.
        let terminal = if let Some(attachment) = attachment {
            div().relative().size_full().child(terminal).child(attachment).into_any_element()
        } else {
            terminal.into_any_element()
        };
        let overflow = match (self.phase, self.skills_unhidden) {
            (Phase::Live(_), 0) => None,
            (Phase::Live(_), 1) => Some("1 library skill visible (launch cap)".into()),
            (Phase::Live(_), count) => Some(format!("{count} library skills visible (launch cap)")),
            _ => None,
        };
        let notice = overflow.map(|text| {
            div()
                .id("skills-overflow")
                .selector(|| format!("skills-overflow-{}", self.spec.id))
                .flex_none()
                .px(u(8.))
                .py(u(2.))
                .bg(shell.attention)
                .text_color(shell.on_status)
                .child(text)
        });
        match notice {
            Some(notice) => {
                div().size_full().flex().flex_col().child(notice).child(div().flex_1().min_h_0().child(terminal)).into_any_element()
            }
            None => terminal,
        }
    }
}

// The IME. Composition (marked) text lives only here, drawn at the cursor; it
// reaches the session when the IME commits it (replace_text_in_range) or when
// the platform ends the composition keeping it (unmark_text). Plain typing
// arrives the same way, as committed text.
impl EntityInputHandler for TermPane {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let m = self.marked.as_ref()?;
        let len = utf16_len(&m.text);
        // A boundary inside a surrogate pair widens the range to the whole
        // character, and `adjusted` reports the range actually returned.
        let start = utf8_floor(&m.text, range.start.min(len));
        let end = utf8_at(&m.text, range.end.min(len)).max(start);
        *adjusted = Some(utf16_of(&m.text, start)..utf16_of(&m.text, end));
        Some(m.text[start..end].to_string())
    }

    fn selected_text_range(&mut self, _ignore_disabled: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.marked.as_ref().map(|m| m.selected.clone()).unwrap_or(0..0), reversed: false })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..utf16_len(&m.text))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.marked.take() {
            if !m.text.is_empty() {
                self.send_input(&m.text, true, cx);
            }
            cx.notify();
        }
    }

    fn replace_text_in_range(&mut self, _range: Option<Range<usize>>, text: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let _input = crate::diagnostics::keys::input_time();
        let changed = self.marked.take().is_some();
        if !text.is_empty() {
            self.send_input(text, true, cx);
        }
        if changed {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!new_text.is_empty()).then(|| {
            let len = utf16_len(new_text);
            let selected = new_selected.map(|r| r.start.min(len)..r.end.min(len)).unwrap_or(len..len);
            Marked { text: new_text.to_string(), selected }
        });
        cx.notify();
    }

    /// The cursor's cell, moved right by the width of the composition before
    /// `range.start`, so the candidate window sits at the text being composed.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let g = self.geom.get();
        let (col, row) = g.cursor.unwrap_or((0, 0));
        let before = self.marked.as_ref().map(|m| m.text[..utf8_at(&m.text, range.start)].width()).unwrap_or(0);
        // Kept on the grid: a composition running past the right edge would
        // put the candidate window off it.
        let col = (col + before).min(g.cols.saturating_sub(1));
        let origin = point(g.origin.x + g.cell_w * col as f32, g.origin.y + g.line_h * row as f32);
        Some(Bounds::new(origin, size(g.cell_w, g.line_h)))
    }

    fn character_index_for_point(&mut self, _point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        None
    }
}
