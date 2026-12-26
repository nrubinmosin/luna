//! The window's one way out and one way in. Out: the host's commands, by the
//! names and with the camelCase arguments the React page uses today
//! (`src/ipc/*.ts`), so the window asks for what the page asks for. In: the
//! events the host sends, `(name, payload)` as the page hears them, and work
//! the host wants done on the window's thread. The crate knows nothing of what
//! answers: the app hosts it (luna_lib's native.rs), a fake does in the tests
//! and the shots (demo.rs).
//!
//! A session's output is the one thing that does not come in through the
//! inbox: the host hands it to the session's `OutputSink`, off the window's
//! thread.

use crate::identity::{Binding, Target};
use futures::channel::mpsc;
use futures::{FutureExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// A command's answer, or why there is none.
pub type Answer<T = Value> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Authority for one action, captured before it can yield. Follow-up work
/// never looks up a newer connection, even if the same IDs exist there.
#[derive(Clone)]
pub(crate) struct Attachment {
    host: Arc<dyn Host>,
    binding: Binding,
    paths: SessionPaths,
    target_only: bool,
}

impl Attachment {
    pub(crate) const CHANGED: &str = "the core attachment changed; try again";

    pub(crate) fn capture(host: &Arc<dyn Host>) -> Self {
        Self { binding: host.binding(), paths: host.session_paths(), host: host.clone(), target_only: false }
    }

    /// Target-local work can survive the relay loss it causes.
    pub(crate) fn for_target(host: &Arc<dyn Host>) -> Self {
        Self { target_only: true, ..Self::capture(host) }
    }

    pub(crate) fn binding(&self) -> &Binding {
        &self.binding
    }

    pub(crate) fn ensure_current(&self) -> Result<(), String> {
        if self.host.attachment_current()
            && (if self.target_only { self.host.binding().same_target(&self.binding) } else { self.host.binding() == self.binding })
            && self.host.session_paths() == self.paths
        {
            Ok(())
        } else {
            Err(Self::CHANGED.into())
        }
    }

    pub(crate) fn call(&self, cmd: &str, args: Value) -> Answer {
        let answer = self.ensure_current().map(|()| self.host.call_bound(&self.binding, cmd, args));
        let scope = self.clone();
        Box::pin(async move {
            let result = answer?.await;
            scope.ensure_current()?;
            result
        })
    }

    pub(crate) fn send(&self, cmd: &str, args: Value) -> Result<(), String> {
        self.ensure_current()?;
        self.host.send_bound(&self.binding, cmd, args)
    }

    pub(crate) fn read_text_file(&self, path: String) -> Answer<FileRead> {
        let read = self.ensure_current().map(|()| self.host.clone().read_text_file(path));
        let scope = self.clone();
        Box::pin(async move {
            let result = read?.await;
            scope.ensure_current()?;
            result
        })
    }

    pub(crate) fn write_clipboard_text(&self, text: String) -> crate::desktop::Pending<()> {
        match self.ensure_current() {
            Ok(()) => self.host.write_clipboard_text(text),
            Err(error) => Box::pin(async move { Err(error) }),
        }
    }

    /// Stamp each event at delivery, including batches already taken by
    /// the pump. Only a guest coordinator can change on a live reader.
    /// Once shown, a question keeps this exact scope through its answer.
    pub(crate) fn for_event(host: &Arc<dyn Host>, origin: Option<&Binding>) -> Option<Self> {
        let scope = Self::capture(host);
        let matches = origin.is_none_or(|b| match b.target {
            Target::ThisPc => *b == scope.binding,
            Target::Docker(_) => b.same_reader(&scope.binding),
        });
        (matches && host.attachment_current()).then_some(scope)
    }

    pub(crate) fn same_reader(&self, other: &Self) -> bool {
        self.binding.same_reader(&other.binding) && self.paths == other.paths
    }

    pub(crate) fn target(&self) -> &Target {
        &self.binding.target
    }

    pub(crate) fn refreshed_reader(&self) -> Self {
        let now = Self::capture(&self.host);
        if self.same_reader(&now) { now } else { self.clone() }
    }

    /// The link the same target has now, for a new action of the person's on
    /// something an earlier link showed. Another target is never taken: the
    /// old scope then refuses the action itself.
    pub(crate) fn present(&self) -> Self {
        let now = Self::capture(&self.host);
        if self.binding.same_target(&now.binding) && self.paths == now.paths { now } else { self.clone() }
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.host, &other.host) && self.binding == other.binding && self.paths == other.paths
    }

    pub(crate) fn revision(&self) -> Option<u64> {
        self.binding.revision
    }

    pub(crate) fn session_paths(&self) -> SessionPaths {
        self.paths
    }
}

/// The largest file the viewer shows, in bytes on the disk.
pub const FILE_MAX: u64 = 2 << 20;

/// A viewer snapshot and a check tied to its admitted folder and file name.
pub struct FileRead {
    pub contents: Value,
    pub modified: Option<Box<dyn Fn() -> Answer + Send + Sync>>,
}

/// Path rules come from the originating attachment, not from the machine
/// running GPUI. An asynchronous picker captures this before it asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionPaths {
    #[default]
    ThisPc,
    GuestLinux(u64),
}

impl SessionPaths {
    pub fn is_guest(self) -> bool {
        matches!(self, Self::GuestLinux(_))
    }

    pub fn windows(self) -> bool {
        !self.is_guest() && cfg!(windows)
    }

    pub fn same(self, a: &str, b: &str) -> bool {
        crate::state::same_path_on(a, b, self.windows())
    }

    pub fn separator(self, ch: char) -> bool {
        ch == '/' || (!self.is_guest() && ch == '\\')
    }

    /// A path of Claude Code's, which writes them all with forward slashes,
    /// as the window has the others.
    pub fn native(self, path: &str) -> String {
        if self.windows() { path.replace('/', "\\") } else { path.to_owned() }
    }

    pub fn child(self, parent: &str, name: &str) -> String {
        if self.is_guest() {
            format!("{}/{name}", parent.trim_end_matches('/'))
        } else {
            std::path::Path::new(parent).join(name).to_string_lossy().into_owned()
        }
    }

    pub fn leaf(self, path: &str) -> &str {
        path.trim_end_matches(|c| self.separator(c)).rsplit(|c| self.separator(c)).next().filter(|s| !s.is_empty()).unwrap_or(path)
    }
}

/// What the window asks of the app: its commands, and the desktop's
/// services (desktop.rs).
pub trait Host: crate::desktop::Desktop + Send + Sync + 'static {
    fn session_paths(&self) -> SessionPaths {
        SessionPaths::ThisPc
    }

    fn attachment_current(&self) -> bool {
        true
    }

    /// A lost Remove reply keeps its workspace sealed. The host signals
    /// only if a fresh registry snapshot confirms it is still registered.
    fn pending_removal(&self) -> Option<futures::channel::oneshot::Receiver<()>> {
        None
    }

    fn offers_environments(&self) -> bool {
        false
    }

    #[cfg(luna_test)]
    fn test_tray_quit(&self) {}

    #[cfg(luna_test)]
    fn test_drop_link(&self) {}

    #[cfg(luna_test)]
    fn probe_signin(&self, _challenge: &str, _submit: bool) -> std::io::Result<Option<String>> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    /// A command answered off the window's thread: the future resolves when
    /// the answer is there, and the window waits for it on a task, never on
    /// its thread.
    fn call(&self, cmd: &str, args: Value) -> Answer;

    fn binding(&self) -> Binding {
        Binding::default()
    }

    fn call_bound(&self, _: &Binding, cmd: &str, args: Value) -> Answer {
        self.call(cmd, args)
    }

    fn read_text_file(self: Arc<Self>, path: String) -> Answer<FileRead> {
        let answer = self.call(cmd::READ_TEXT_FILE, serde_json::json!({ "path": path }));
        Box::pin(async move { Ok(FileRead { contents: answer.await?, modified: None }) })
    }

    /// Keystrokes, resizes, the window's light or dark and its own settings:
    /// handed over on the window's thread in the order they come, never answered. An error says
    /// the command could not be handed over at all.
    fn send(&self, cmd: &str, args: Value) -> Result<(), String>;

    fn send_bound(&self, _: &Binding, cmd: &str, args: Value) -> Result<(), String> {
        self.send(cmd, args)
    }

    /// Hands `session`'s output (`event::PTY_OUTPUT`) to `sink` from now on,
    /// in place of any sink before.
    fn route_output(&self, session: &str, sink: Arc<dyn OutputSink>);

    /// Lets `session`'s route go while it still leads to `sink`, so that a
    /// pane that goes never takes the route a later one has taken.
    fn unroute_output(&self, session: &str, sink: &Arc<dyn OutputSink>);
}

pub(crate) trait CommandSource {
    fn command(&self, name: &str, args: Value) -> Answer;
}

impl CommandSource for Arc<dyn Host> {
    fn command(&self, name: &str, args: Value) -> Answer {
        self.call(name, args)
    }
}

impl CommandSource for Attachment {
    fn command(&self, name: &str, args: Value) -> Answer {
        self.call(name, args)
    }
}

/// Where a session's output goes: a terminal pane's parser, on a thread of
/// the pane's own. A session can write megabytes a second, and the window's
/// thread is for input and frames: the host hands each chunk straight from
/// the thread that reads it to the sink, and the pane has the window draw once
/// it has parsed (a `Mailbox::run_on_ui`, or a notify of its entity).
pub trait OutputSink: Send + Sync + 'static {
    /// The session's output, in the order it came, and where its text starts
    /// in all the session has sent (`pty://output`'s `offset`, UTF-8 bytes),
    /// when the core says. False once the pane is gone: the host lets go of
    /// the sink.
    fn bytes(&self, data: &[u8], offset: Option<u64>) -> bool;

    fn bytes_at(&self, data: &[u8], offset: Option<u64>, _: Option<u64>) -> bool {
        self.bytes(data, offset)
    }

    /// The target budget refused a piece. Keep the reader connected
    /// and account for the loss in this pane's usual drop notice.
    fn dropped(&self, _bytes: usize, _offset: Option<u64>, _relay: Option<u64>) {}

    fn metered(&self, data: &[u8], offset: Option<u64>, relay: Option<u64>, _charge: Option<OutputCharge>) -> bool {
        self.bytes_at(data, offset, relay)
    }

    fn metered_timed(
        &self,
        data: &[u8],
        offset: Option<u64>,
        relay: Option<u64>,
        charge: Option<OutputCharge>,
        _timing: Option<crate::diagnostics::keys::Arrival>,
    ) -> bool {
        self.metered(data, offset, relay, charge)
    }
}

/// Shared across all panes of a target, even across reconnects. Keep the charge with
/// the data even when a parser holds it while waiting for a backlog.
#[derive(Default)]
pub struct OutputBudget(Arc<Mutex<Usage>>, Option<Arc<Mutex<Usage>>>);

pub struct OutputCharge(Arc<Mutex<Usage>>, usize, Option<Arc<Mutex<Usage>>>);

impl OutputBudget {
    // Sixteen full pane allowances. Ordinary bursts should hit the
    // individual parser's limits first, even on a busy board.
    pub const BYTES: usize = 256 << 20;
    const PIECES: usize = 65_536;

    pub fn reserve(&self, bytes: usize) -> Option<OutputCharge> {
        let mut used = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if used.count >= Self::PIECES || bytes > Self::BYTES - used.bytes {
            return None;
        }
        if let Some(guests) = &self.1 {
            let mut guests = guests.lock().unwrap_or_else(|e| e.into_inner());
            if guests.count >= Self::PIECES * 4 || bytes > Self::BYTES * 4 - guests.bytes {
                return None;
            }
            guests.charge(bytes);
        }
        used.charge(bytes);
        Some(OutputCharge(self.0.clone(), bytes, self.1.clone()))
    }
}

impl Drop for OutputCharge {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).release(self.1);
        if let Some(guests) = &self.2 {
            guests.lock().unwrap_or_else(|e| e.into_inner()).release(self.1);
        }
    }
}

/// The commands the window names.
pub mod cmd {
    /// `CoreStateDto` of the window's line to the core.
    pub const CORE_STATE: &str = "core_state";
    /// Stops the running core and starts one of this build: `{ revision }`,
    /// that of the state the window offered it on (`CoreState`). The host does
    /// nothing once the state has moved on from it.
    pub const CORE_RESTART: &str = "core_restart";
    /// `{}`: whether this core has never been able to read Luna's settings,
    /// `{ path, why, gone }` or null. It reads the file again to answer.
    pub const SETTINGS_UNREAD: &str = "settings_unread";
    /// `{}`: the settings file it could not read is gone, and the person
    /// starts with the defaults. Refused while there is a file.
    pub const SETTINGS_DEFAULTS: &str = "settings_defaults";
    /// Keeps the theme the person chose for the next start: `{ theme }`.
    /// Sent, so the choices reach the host in the order they were made.
    pub const SET_WINDOW_THEME: &str = "set_window_theme";
    /// Tells the core what the window shows: `{ dark }`, as a core comes up and at
    /// each change of light and dark, for the CLIs that cannot see it for
    /// themselves. Sent, so the last one said is the one that holds, and a chat
    /// started after it is drawn by it.
    pub const FOLLOW_THEME: &str = "follow_theme";
    /// Starts a chat's CLI, or reattaches to it if it runs: the page's
    /// arguments (src/ipc/sessions.ts), answered with `{ backlog, generation }`.
    pub const ENSURE_CLAUDE_SESSION: &str = "ensure_claude_session";
    pub const ENSURE_CODEX_SESSION: &str = "ensure_codex_session";
    /// Ends a session: `{ id }`, answered once it is gone from the core (the
    /// CLI is given its few seconds to quit first).
    pub const KILL_SESSION: &str = "kill_session";
    /// The escapes that put back the terminal modes a session's CLI set:
    /// `{ id }`, answered with a string.
    pub const SESSION_MODES: &str = "session_modes";
    /// Read-only session details by Luna ID, including a redacted launch record.
    pub const SESSION_PROPERTIES: &str = "session_properties";
    /// Open an existing local directory in the desktop file manager.
    pub const OPEN_SESSION_FOLDER: &str = "open_session_folder";
    /// One page of guest directory names. An empty path starts in guest work.
    pub const FOLDER_CHILDREN: &str = "folder_children";
    pub const PROJECT_FOLDER_CREATE: &str = "project_folder_create";
    /// Input for a session: `{ id, data }`.
    pub const WRITE_SESSION: &str = "write_session";
    /// A session's PTY size: `{ id, cols, rows, pixelWidth, pixelHeight }`,
    /// the pixels those of the whole grid.
    pub const RESIZE_SESSION: &str = "resize_session";
    /// The window's own state as the host keeps it, and on the first start
    /// what 0.19's window kept: `{ saved, kept, aside, readError, old,
    /// oldError }`. `saved` is the last `save_window_state` text read back,
    /// or null when there is none; `kept` where the host kept a copy of a
    /// file that did not all read (`WindowState::read`'s `Lost`), `aside`
    /// where it put one that was no JSON. `readError` says the file is there
    /// and could not be read: nothing is to be imported or written then.
    /// With no file, or one whose import failed and left it empty, `old` is
    /// each key of the WebView's Local Storage as its text, or `oldError`
    /// why it could not be read (both null when there was no such store).
    pub const WINDOW_STATE: &str = "window_state";
    /// Keeps the window's state: `{ text, seq }`, the whole of it, which
    /// replaces what was kept. Sent, so the host has the states in the order
    /// they were made; it writes the latest, lets an older one go, and says
    /// of each it tried whether it was written (`event::STATE_SAVED`).
    pub const SAVE_WINDOW_STATE: &str = "save_window_state";
    /// `{}`, as the window quits: the host writes the latest state it was
    /// sent now, a write waiting to be tried again included, and answers
    /// `{ seq }`, the number of the newest state written, once it is, or why
    /// it was not. The window quits only if that is the newest it sent: a
    /// state sent after the host's flush finished is flushed again.
    pub const FLUSH_WINDOW_STATE: &str = "flush_window_state";
    /// The accounts Luna knows: `[{ provider, name, path }]`.
    pub const LIST_ACCOUNTS: &str = "list_accounts";
    /// Every chat's session as the core sees it: `{ chats: [{ id,
    /// accountPath }] }`, answered `[{ id, meta }]` (`SessionMetaDto`).
    pub const SESSIONS_META: &str = "sessions_meta";
    /// `{ id, key }`: the person has dealt with what a chat's report asks,
    /// the one they saw (`Question::key`).
    pub const CLEAR_QUESTION: &str = "clear_question";
    /// The CLI's title for a session not running: `{ provider, accountPath,
    /// sessionId }`, answered `{ title, renamed }` or null.
    pub const SAVED_TITLE: &str = "saved_title";
    /// Every chat's name and board, for `luna_session_list`: `{ names: { id:
    /// name }, groups: { id: board } }`, boards from 0, the whole list each
    /// time (the page's `chatNames`).
    pub const CHAT_NAMES: &str = "chat_names";
    /// `{}`: the chats whose worktrees Claude Code is removing now, `[{ id,
    /// name }]`, as `event::PTY_REMOVING` lists them: asked as a core comes
    /// up, a window having heard none of the events before it.
    pub const WORKTREE_REMOVALS: &str = "worktree_removals";
    /// `{ path }`, answered with `{ text, lineCount, modified, encodingNote }`.
    pub const READ_TEXT_FILE: &str = "read_text_file";
    /// `{ path }`: the same of a file in the environment, read by its core.
    pub const READ_GUEST_TEXT_FILE: &str = "read_guest_text_file";
    /// `{ path }`: when that file was last modified, or null once the viewer
    /// could not read it any more.
    pub const GUEST_TEXT_FILE_MODIFIED: &str = "guest_text_file_modified";
    pub const OPEN_TEXT_FILE_FOLDER: &str = "open_text_file_folder";
    pub const OPEN_TEXT_FILE_EDITOR: &str = "open_text_file_editor";
    /// `{ id }`: the saved chat's checked launch path, display name and
    /// whether that path is in a linked worktree.
    pub const PANE_REPOSITORY: &str = "pane_repository";
    /// `{ id }`: open the saved chat's checked launch folder. Returns the
    /// folder description and any error from opening it.
    pub const OPEN_PANE_FOLDER: &str = "open_pane_folder";

    /// Called, each one the host must answer (a test in luna_lib holds its
    /// dispatch to this list).
    pub const ALL: &[&str] = &[
        CHAT_NAMES,
        CORE_STATE,
        CORE_RESTART,
        SETTINGS_UNREAD,
        SETTINGS_DEFAULTS,
        ENSURE_CLAUDE_SESSION,
        ENSURE_CODEX_SESSION,
        KILL_SESSION,
        SESSION_MODES,
        SESSION_PROPERTIES,
        OPEN_SESSION_FOLDER,
        FOLDER_CHILDREN,
        PROJECT_FOLDER_CREATE,
        WINDOW_STATE,
        FLUSH_WINDOW_STATE,
        LIST_ACCOUNTS,
        SESSIONS_META,
        CLEAR_QUESTION,
        SAVED_TITLE,
        WORKTREE_REMOVALS,
        READ_TEXT_FILE,
        READ_GUEST_TEXT_FILE,
        GUEST_TEXT_FILE_MODIFIED,
        OPEN_TEXT_FILE_FOLDER,
        OPEN_TEXT_FILE_EDITOR,
        PANE_REPOSITORY,
        OPEN_PANE_FOLDER,
    ];
    /// Sent, each one the host must take (held so by the same test).
    pub const SENT: &[&str] = &[SET_WINDOW_THEME, FOLLOW_THEME, WRITE_SESSION, RESIZE_SESSION, SAVE_WINDOW_STATE];
}

/// The events the window listens to.
pub mod event {
    /// The line to the core changed: a `CoreStateDto` with its `revision`.
    pub const CORE_STATE: &str = "core://state";
    /// As `cmd::SETTINGS_UNREAD` answers, each time it changes.
    pub const SETTINGS_UNREAD: &str = "settings://unread";
    pub const LIBRARY_INCOMING: &str = "library://incoming";
    /// A chat changed settings of This PC's (core mcp/settings/set.rs): null.
    /// An open page reads again, or its next click would send the old ones.
    pub const SETTINGS_CHANGED: &str = "settings://changed";
    /// The person allowed a chat's changes of the settings, and none was made
    /// (core mcp/settings/set.rs): null.
    pub const SETTINGS_NOT_MADE: &str = "settings://not-made";
    pub const ENVIRONMENT_DELIVERY: &str = "environment://delivery";
    /// An environment said something new of the Library's hooks: `{ id }` (core
    /// library/hooks/places.rs).
    pub const LIBRARY_HOOKS_TOLD: &str = "library://hooks";
    /// An environment's pass over its accounts has ended with something else
    /// to show than before (core library/exchange/guest.rs `passed`): null.
    pub const LIBRARY_LAID_OUT: &str = "library://laid-out";
    /// A session's output: `{ id, data }`. Never in the inbox: the host hands
    /// it to the session's `OutputSink`, when one is routed (`Host::route_output`).
    pub const PTY_OUTPUT: &str = "pty://output";
    /// A session's exit: `{ id, code, generation }`, the spawn's number as
    /// its start answered it.
    pub const PTY_EXIT: &str = "pty://exit";
    /// A session refused input: `{ id, waitingKb }`, once a stretch.
    pub const PTY_INPUT_REFUSED: &str = "pty://input-refused";
    /// The core closed every session for a shutdown of the PC that was then
    /// taken back (power/machine.rs): `{ why }`. Every pane starts its over.
    pub const START_OVER: &str = "pty://start-over";
    /// A desktop notification the core asks for: `{ title, body, chatId }`
    /// (power/machine.rs), shown as the page showed it.
    pub const NOTIFY: &str = "ui://notify";
    /// The host wrote the window's state `seq` (`cmd::SAVE_WINDOW_STATE`),
    /// or failed to: `{ seq, error }`. It tries a failed one again until a
    /// newer one replaces it.
    pub const STATE_SAVED: &str = "window://state-saved";
    /// The background helpers changed: every row, as `background_helpers`
    /// answers (background/rows.rs `changed`).
    pub const HELPERS: &str = "agent://background";
    /// Claude Code is removing these chats' worktrees on its way out, let
    /// finish by the core: `[{ id, name }]`, every time it changes (pty/mod.rs
    /// `publish_removals`), stamped with the core that sent it.
    pub const PTY_REMOVING: &str = "pty://removing";
    pub const DOCKER_HELD: &str = "docker-proxy://held";
    /// What only the person can settle about a helper (core
    /// agents/operator.rs): `{ id, leftMs, question }`, and `{ id }` once it
    /// is over.
    pub const HELPER_APPROVAL: &str = "helper-approval://ask";

    /// Every event the inbox takes beside the desktop's and the status bar's
    /// (`desktop::event`, `status::event`); any other is dropped before it is
    /// queued (`wants`). A view that listens to a new event adds it here.
    pub const ALL: &[&str] = &[
        CORE_STATE,
        SETTINGS_UNREAD,
        ENVIRONMENT_DELIVERY,
        LIBRARY_HOOKS_TOLD,
        LIBRARY_INCOMING,
        SETTINGS_CHANGED,
        SETTINGS_NOT_MADE,
        LIBRARY_LAID_OUT,
        PTY_EXIT,
        PTY_INPUT_REFUSED,
        START_OVER,
        NOTIFY,
        STATE_SAVED,
        HELPERS,
        PTY_REMOVING,
        DOCKER_HELD,
        HELPER_APPROVAL,
    ];
    /// Of those, the ones where only the latest counts: one waits in the
    /// inbox at most, a newer replacing it, and where the payload carries a
    /// `revision`, an older one never replacing a newer (`Mailbox::event`).
    pub const LATEST: &[&str] = &[CORE_STATE];

    /// The inbox takes `name`: one of these, or of the desktop's or the
    /// panels'.
    pub fn wants(name: &str) -> bool {
        ALL.contains(&name)
            || crate::desktop::event::ALL.contains(&name)
            || crate::panels::event::ALL.contains(&name)
            || crate::status::event::ALL.contains(&name)
    }
}

/// What comes into the window.
pub(crate) enum Message {
    Event {
        name: String,
        payload: Value,
    },
    /// The latest payload of an `event::LATEST` event waits in `Latest`.
    Latest(&'static str),
    TrustedLatest(TrustedKey),
    Ready(Binding, mpsc::UnboundedSender<Message>),
    /// A retired reader's turn still counts against the pump's batch.
    Skipped,
    Scoped {
        origin: Option<Binding>,
        name: String,
        payload: Value,
        current: Box<dyn FnOnce() -> bool + Send>,
        _reservation: Option<Reservation>,
    },
    /// An OS click carries its display-time target outside the wire protocol.
    Toast(crate::state::Place, Box<dyn FnOnce() -> bool + Send>),
    Attachment(usize, String, Arc<dyn Host>),
    Removed(Target),
    Registry(Vec<crate::identity::EnvironmentId>),
    Local(Target, String, Value),
    Run(Box<dyn FnOnce() + Send>),
    Request(crate::desktop::Request),
}

/// The latest payload of each `event::LATEST` event not taken yet.
type Latest = Arc<Mutex<HashMap<&'static str, Value>>>;
type TrustedKey = (&'static str, u64);
type TrustedLatest = Arc<Mutex<HashMap<TrustedKey, (u64, Message)>>>;

/// The host's end of the window's inbox: cheap to clone, usable from any
/// thread. Each send says whether the window is still there to take it.
#[derive(Clone)]
pub struct Mailbox {
    tx: mpsc::UnboundedSender<Message>,
    latest: Latest,
    trusted_latest: TrustedLatest,
    queues: Queues,
    budget: Arc<Mutex<Budget>>,
    outputs: OutputBudgets,
    guest_outputs: Arc<Mutex<Usage>>,
}

type OutputBudgets = Arc<Mutex<HashMap<Target, std::sync::Weak<Mutex<Usage>>>>>;

// An entry, even an empty one, owns exactly one Ready token. Keep it
// until the pump consumes that token, including across reader changes.
type Queues = Arc<Mutex<HashMap<Target, VecDeque<Message>>>>;

fn retire(queues: &mut HashMap<Target, VecDeque<Message>>, origin: &Binding) {
    if let Some(queue) = queues.get_mut(&origin.target) {
        queue.retain(|msg| !matches!(msg, Message::Scoped { origin: Some(b), .. } if b.same_reader(origin)));
    }
}

#[derive(Default)]
struct Usage {
    count: usize,
    bytes: usize,
}

impl Usage {
    fn full(&self, bytes: usize, links: usize) -> bool {
        self.count >= 256 * links || bytes > (4 << 20) * links - self.bytes
    }

    fn charge(&mut self, bytes: usize) {
        self.count += 1;
        self.bytes += bytes;
    }

    fn release(&mut self, bytes: usize) {
        self.count -= 1;
        self.bytes -= bytes;
    }
}

#[derive(Default)]
struct Budget {
    guests: Usage,
    targets: HashMap<Target, Usage>,
}

pub(crate) struct Reservation(Arc<Mutex<Budget>>, Target, usize);

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut budget = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(self.1, Target::Docker(_)) {
            budget.guests.release(self.2);
        }
        let used = budget.targets.get_mut(&self.1).unwrap();
        used.release(self.2);
        if used.count == 0 {
            budget.targets.remove(&self.1);
        }
    }
}

impl Mailbox {
    /// A detached route may still have parser jobs holding charges.
    pub fn output_budget(&self, target: &Target) -> OutputBudget {
        let mut outputs = self.outputs.lock().unwrap_or_else(|e| e.into_inner());
        outputs.retain(|_, usage| usage.strong_count() != 0);
        let usage = outputs.entry(target.clone()).or_default();
        let budget = usage.upgrade().unwrap_or_default();
        *usage = Arc::downgrade(&budget);
        OutputBudget(budget, matches!(target, Target::Docker(_)).then(|| self.guest_outputs.clone()))
    }

    /// Release only this reader's queued events. A replacement reader
    /// on the same target may have already started sending.
    pub fn retire(&self, origin: &Binding) {
        retire(&mut self.queues.lock().unwrap_or_else(|e| e.into_inner()), origin);
    }

    /// A target cannot gain a second allowance by reconnecting. Charge
    /// through delivery, including the batch on the window thread.
    pub fn scoped_event(
        &self,
        origin: Binding,
        name: &str,
        payload: Value,
        bytes: usize,
        current: impl FnOnce() -> bool + Send + 'static,
    ) -> bool {
        let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let guest = matches!(origin.target, Target::Docker(_));
        // Preserve the position of a waiting status update. A replacement
        // changes its byte charge but never takes another event slot.
        if crate::status::event::LATEST.contains(&name)
            && let Some(queue) = queues.get_mut(&origin.target)
            && let Some(Message::Scoped { payload: old, current: check, _reservation: Some(charge), .. }) = queue.iter_mut().find(
                |msg| matches!(msg, Message::Scoped { origin: Some(b), name: queued, .. } if b.same_reader(&origin) && queued == name),
            )
        {
            if revision(old) <= revision(&payload) {
                let mut budget = self.budget.lock().unwrap_or_else(|e| e.into_inner());
                let full = guest && bytes > (16 << 20) - (budget.guests.bytes - charge.2);
                let used = budget.targets.get_mut(&origin.target).unwrap();
                if full || bytes > (4 << 20) - (used.bytes - charge.2) {
                    drop(budget);
                    retire(&mut queues, &origin);
                    return false;
                }
                used.bytes = used.bytes - charge.2 + bytes;
                if guest {
                    budget.guests.bytes = budget.guests.bytes - charge.2 + bytes;
                }
                charge.2 = bytes;
                *old = payload;
                *check = Box::new(current);
            }
            return !self.tx.is_closed();
        }
        let mut budget = self.budget.lock().unwrap_or_else(|e| e.into_inner());
        if (guest && budget.guests.full(bytes, 4))
            || budget.targets.get(&origin.target).is_some_and(|used| used.full(bytes, 1))
            || bytes > 4 << 20
        {
            // The reader will close. Release its queued charges before
            // the replacement can arrive, even with the UI stalled.
            drop(budget);
            retire(&mut queues, &origin);
            return false;
        }
        budget.targets.entry(origin.target.clone()).or_default().charge(bytes);
        if guest {
            budget.guests.charge(bytes);
        }
        drop(budget);
        let reservation = Reservation(self.budget.clone(), origin.target.clone(), bytes);
        let ready = queues.contains_key(&origin.target);
        let queue = queues.entry(origin.target.clone()).or_default();
        queue.push_back(Message::Scoped {
            origin: Some(origin.clone()),
            name: name.into(),
            payload,
            current: Box::new(current),
            _reservation: Some(reservation),
        });
        // Only one turn per ready link in the inbox. The next goes to
        // the back, behind other ready links and host work.
        if (!ready && self.tx.unbounded_send(Message::Ready(origin.clone(), self.tx.clone())).is_err()) || self.tx.is_closed() {
            queues.remove(&origin.target);
            return false;
        }
        true
    }

    pub(crate) fn toast(&self, place: crate::state::Place, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        self.tx.unbounded_send(Message::Toast(place, Box::new(current))).is_ok()
    }

    pub fn attachment(&self, position: usize, name: String, host: Arc<dyn Host>) -> bool {
        self.tx.unbounded_send(Message::Attachment(position, name, host)).is_ok()
    }

    /// Connection state is generated by the host. A full guest event
    /// queue must not suppress the host's report that it closed the link.
    pub fn local(&self, target: Target, name: &str, payload: Value) -> bool {
        self.tx.unbounded_send(Message::Local(target, name.to_owned(), payload)).is_ok()
    }

    /// A successful native inspection, including stopped registrations.
    pub fn registry(&self, ids: Vec<crate::identity::EnvironmentId>) {
        let _ = self.tx.unbounded_send(Message::Registry(ids));
    }

    pub fn removed(&self, target: Target) {
        let _ = self.tx.unbounded_send(Message::Removed(target));
    }

    /// Only host-generated events bypass the budgets for core readers.
    pub fn trusted_scoped_event(&self, name: &str, payload: Value, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        self.tx
            .unbounded_send(Message::Scoped { origin: None, name: name.into(), payload, current: Box::new(current), _reservation: None })
            .is_ok()
    }

    /// Coalesce native link state independently of the event budget.
    pub fn native_event(&self, scope: (u64, u64), name: &str, payload: Value, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        let Some(&key) = event::LATEST.iter().chain(crate::status::event::LATEST).find(|&&e| e == name) else {
            return self.trusted_scoped_event(name, payload, current);
        };
        // A newly selected target must not replace a note already ahead of
        // its own Attachment in the inbox.
        let key = (key, scope.0);
        let mut waiting = self.trusted_latest.lock().unwrap_or_else(|e| e.into_inner());
        if self.tx.is_closed() {
            return false;
        }
        let new_order = (scope.1, revision(&payload));
        let message = || Message::Scoped { origin: None, name: name.into(), payload, current: Box::new(current), _reservation: None };
        if let Some((older_scope, Message::Scoped { payload: older, .. })) = waiting.get(&key) {
            if (*older_scope, revision(older)) <= new_order {
                waiting.insert(key, (scope.1, message()));
            }
            return !self.tx.is_closed();
        }
        waiting.insert(key, (scope.1, message()));
        self.tx.unbounded_send(Message::TrustedLatest(key)).is_ok()
    }

    /// An event for the window, as the page would hear it. One the window
    /// does not take (`event::wants`) is dropped here; one of `event::LATEST`
    /// replaces the one still waiting, unless that one's `revision` is newer.
    pub fn event(&self, name: &str, payload: Value) -> bool {
        if !event::wants(name) {
            return !self.tx.is_closed();
        }
        let Some(&latest) = event::LATEST.iter().chain(crate::status::event::LATEST).find(|&&e| e == name) else {
            return self.tx.unbounded_send(Message::Event { name: name.to_owned(), payload }).is_ok();
        };
        let mut waiting = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        if self.tx.is_closed() {
            return false;
        }
        match waiting.get_mut(latest) {
            Some(older) => {
                if revision(older) <= revision(&payload) {
                    *older = payload;
                }
                !self.tx.is_closed()
            }
            // Nothing waiting: the payload, and a note in the queue where it
            // takes its turn. Both under the lock, so the pump cannot find the
            // note before the payload is there.
            None => {
                waiting.insert(latest, payload);
                self.tx.unbounded_send(Message::Latest(latest)).is_ok()
            }
        }
    }

    /// Asks the window to come up or the app to quit (desktop.rs), after
    /// whatever came in before it.
    pub fn request(&self, request: crate::desktop::Request) -> bool {
        self.tx.unbounded_send(Message::Request(request)).is_ok()
    }

    /// Runs `f` on the window's thread, after whatever came in before it.
    pub fn run_on_ui(&self, f: impl FnOnce() + Send + 'static) -> bool {
        self.tx.unbounded_send(Message::Run(Box::new(f))).is_ok()
    }
}

/// A payload's place in time: the core it was stamped with (a later core's
/// states count from 1 again, `status::event::stamp`), then its `revision`.
/// One without either is as old as can be.
fn revision(payload: &Value) -> (Option<u64>, Option<u64>) {
    (crate::status::event::core_of(payload), payload.get("revision").and_then(Value::as_u64))
}

/// The window's end, drained by one task on its thread (lib.rs `pump`).
pub struct Inbox {
    queues: Queues,
    rx: mpsc::UnboundedReceiver<Message>,
    latest: Latest,
    trusted_latest: TrustedLatest,
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.rx.close();
        self.queues.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.trusted_latest.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl Inbox {
    /// Waits for a message, then takes those already behind it, `max` in all
    /// at most, so that one turn of the window's thread does a bounded amount
    /// of work. None once every mailbox is gone and everything was taken.
    pub(crate) async fn next_batch(&mut self, max: usize) -> Option<Vec<Message>> {
        let first = self.rx.next().await?;
        let mut batch = vec![self.take(first)];
        while batch.len() < max {
            match self.rx.next().now_or_never() {
                Some(Some(message)) => batch.push(self.take(message)),
                _ => break,
            }
        }
        Some(batch)
    }

    fn take(&self, message: Message) -> Message {
        match message {
            Message::Ready(origin, tx) => {
                let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
                let queue = queues.get_mut(&origin.target).expect("one token per queued target");
                // A replacement must take a fresh turn behind its own
                // attachment and state messages, even after a stalled UI.
                let turn = if matches!(queue.front(), Some(Message::Scoped { origin: Some(b), .. }) if b.same_reader(&origin)) {
                    queue.pop_front().unwrap()
                } else {
                    Message::Skipped
                };
                if let Some(Message::Scoped { origin: Some(next), .. }) = queue.front() {
                    let _ = tx.unbounded_send(Message::Ready(next.clone(), tx.clone()));
                } else {
                    queues.remove(&origin.target);
                }
                turn
            }
            Message::Latest(name) => self
                .latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(name)
                .map_or(Message::Skipped, |payload| Message::Event { name: name.to_owned(), payload }),
            Message::TrustedLatest(name) => {
                self.trusted_latest.lock().unwrap_or_else(|e| e.into_inner()).remove(&name).map_or(Message::Skipped, |(_, event)| event)
            }
            message => message,
        }
    }
}

/// A new inbox and the mailbox that feeds it. Unbounded, but little can wait
/// in it: only the events the window takes come in (`event::ALL`), the core's
/// state one at a time (`event::LATEST`), a session's exit and refusals, the
/// core's rare start-over, and the host's own work (the heartbeat's ping). A
/// session's output never does (`OutputSink`).
pub fn mailbox() -> (Mailbox, Inbox) {
    let (tx, rx) = mpsc::unbounded();
    let queues = Queues::default();
    let latest = Latest::default();
    let trusted_latest = TrustedLatest::default();
    (
        Mailbox {
            tx,
            latest: latest.clone(),
            trusted_latest: trusted_latest.clone(),
            queues: queues.clone(),
            budget: Arc::default(),
            outputs: Arc::default(),
            guest_outputs: Arc::default(),
        },
        Inbox { rx, latest, trusted_latest, queues },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn link(digit: char) -> Binding {
        let id = crate::identity::EnvironmentId::try_from(digit.to_string().repeat(32)).unwrap();
        Binding { target: Target::Docker(id), generation: 1, coordinator: None, revision: Some(1), incarnation: Some("a".repeat(32)) }
    }

    #[test]
    fn overflow_releases_only_that_origin_before_an_undrained_reconnect() {
        for origin in [Binding::default(), link('a')] {
            let (mailbox, mut inbox) = mailbox();
            let send = |b, n, bytes| mailbox.scoped_event(b, event::HELPERS, json!(n), bytes, || true);
            assert!(send(origin.clone(), 1, 4 << 20));
            assert!(send(link('b'), 2, 1));
            assert!(!send(origin.clone(), 3, 1));
            assert!(send(Binding { revision: Some(2), ..origin }, 4, 4 << 20));
            let batch = futures::executor::block_on(inbox.next_batch(4)).unwrap();
            assert!(
                matches!(batch.as_slice(), [Message::Skipped, Message::Scoped { payload: a, .. }, Message::Scoped { payload: b, .. }] if a == 2 && b == 4)
            );
        }
    }

    #[test]
    fn repeated_overflows_share_one_turn_and_retirement_is_exact() {
        let (mailbox, mut inbox) = mailbox();
        let send = |revision, bytes| {
            mailbox.scoped_event(Binding { revision: Some(revision), ..link('a') }, event::HELPERS, json!(revision), bytes, || true)
        };
        for revision in 1..=100 {
            assert!(send(revision, 4 << 20));
            assert!(!send(revision, 1));
        }
        assert!(mailbox.run_on_ui(|| {}));
        assert!(send(101, 1));
        assert!(send(102, 1));
        mailbox.retire(&Binding { revision: Some(101), ..link('a') });
        let batch = futures::executor::block_on(inbox.next_batch(4)).unwrap();
        assert!(matches!(batch.as_slice(), [Message::Skipped, Message::Run(_), Message::Scoped { payload, .. }] if payload == 102));
    }

    #[test]
    fn retired_turns_count_toward_the_batch_limit() {
        let (mailbox, mut inbox) = mailbox();
        for digit in ['a', 'b', 'c'] {
            let origin = link(digit);
            assert!(mailbox.scoped_event(origin.clone(), event::HELPERS, Value::Null, 1, || true));
            mailbox.retire(&origin);
        }
        assert!(mailbox.run_on_ui(|| {}));
        let batch = futures::executor::block_on(inbox.next_batch(2)).unwrap();
        assert!(matches!(batch.as_slice(), [Message::Skipped, Message::Skipped]));
        let batch = futures::executor::block_on(inbox.next_batch(2)).unwrap();
        assert!(matches!(batch.as_slice(), [Message::Skipped, Message::Run(_)]));
    }

    #[test]
    fn closing_the_inbox_releases_captured_work_and_reservations() {
        let (mailbox, inbox) = mailbox();
        let held = Arc::new(());
        let captured = held.clone();
        assert!(mailbox.scoped_event(link('a'), event::HELPERS, json!([1]), 20, move || {
            drop(captured);
            true
        }));
        let captured = held.clone();
        assert!(mailbox.native_event((1, 1), event::CORE_STATE, Value::Null, move || {
            drop(captured);
            true
        }));
        drop(inbox);
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(!mailbox.scoped_event(link('b'), event::HELPERS, Value::Null, 20, || true));
        assert!(mailbox.queues.lock().unwrap().is_empty());
        assert!(mailbox.budget.lock().unwrap().targets.is_empty());
    }

    #[test]
    fn a_full_link_yields_to_another_and_the_batch_stays_charged() {
        let (mailbox, mut inbox) = mailbox();
        let send = |origin, n| mailbox.scoped_event(origin, event::HELPERS, json!(n), 10, || true);
        for n in 0..256 {
            assert!(send(link('a'), n));
        }
        assert!(send(link('b'), 999));
        let batch = futures::executor::block_on(inbox.next_batch(2)).unwrap();
        assert!(matches!(&batch[0], Message::Scoped { payload, .. } if payload == 0));
        assert!(matches!(&batch[1], Message::Scoped { payload, .. } if payload == 999));
        assert!(!send(link('a'), 256));
        drop(batch);
        assert!(send(link('a'), 256));
        assert!(send(link('b'), 1000));
    }

    #[test]
    fn replacing_a_status_keeps_one_turn_and_charges_the_new_size() {
        let (mailbox, mut inbox) = mailbox();
        let send = |revision, bytes| {
            mailbox.scoped_event(link('a'), crate::status::event::POWER_STATE, json!({"revision":revision}), bytes, || true)
        };
        assert!(send(2, 1));
        assert!(send(3, 4 << 20));
        assert!(send(1, 1));
        let batch = futures::executor::block_on(inbox.next_batch(2)).unwrap();
        assert!(!mailbox.scoped_event(link('a'), event::HELPERS, Value::Null, 1, || true));
        assert!(matches!(batch.as_slice(), [Message::Scoped { payload, .. }] if payload["revision"] == 3));
        drop(batch);
        assert!(send(4, 4 << 20));
    }

    #[test]
    fn aggregate_and_per_target_bytes_are_bounded_through_delivery() {
        let (mailbox, mut inbox) = mailbox();
        let send = |id, bytes| mailbox.scoped_event(link(id), event::HELPERS, Value::Null, bytes, || true);
        for id in ['a', 'b', 'c', 'd'] {
            assert!(send(id, 4 << 20));
        }
        assert!(!send('e', 1));
        assert!(mailbox.scoped_event(Binding::default(), event::HELPERS, Value::Null, 4 << 20, || true));
        let batch = futures::executor::block_on(inbox.next_batch(1)).unwrap();
        assert!(!send('e', 1));
        drop(batch);
        assert!(send('e', 1));
    }

    #[test]
    fn guest_output_has_a_shared_limit_and_never_uses_this_pc_allowance() {
        let (mailbox, _inbox) = mailbox();
        let held = ['a', 'b', 'c', 'd'].map(|id| mailbox.output_budget(&link(id).target).reserve(OutputBudget::BYTES).unwrap());
        let next = mailbox.output_budget(&link('e').target);
        assert!(next.reserve(1).is_none());
        let native = mailbox.output_budget(&Target::ThisPc).reserve(OutputBudget::BYTES).unwrap();
        drop(held);
        assert!(next.reserve(OutputBudget::BYTES).is_some());
        drop(native);
    }

    #[test]
    fn output_is_charged_until_parsed_independently_per_link() {
        let (mailbox, _inbox) = mailbox();
        let held = mailbox.output_budget(&link('a').target).reserve(OutputBudget::BYTES).unwrap();
        let a = mailbox.output_budget(&link('a').target);
        let b = mailbox.output_budget(&link('b').target);
        assert!(a.reserve(1).is_none());
        assert!(b.reserve(1).is_some());
        drop(held);
        assert!(a.reserve(1).is_some());
    }

    #[test]
    fn only_the_receiving_attachment_can_take_an_event() {
        let host: Arc<dyn Host> = crate::demo::FakeHost::new();
        let origin = host.binding();
        assert!(Attachment::for_event(&host, Some(&origin)).is_some());
        for stale in [
            Binding { target: link('a').target, ..origin.clone() },
            Binding { generation: 1, ..origin.clone() },
            Binding { coordinator: Some(("c".repeat(32), 1)), ..origin.clone() },
            Binding { incarnation: Some("b".repeat(32)), ..origin.clone() },
            Binding { revision: Some(2), ..origin.clone() },
        ] {
            assert!(Attachment::for_event(&host, Some(&stale)).is_none());
        }
    }

    fn events(batch: Vec<Message>) -> Vec<(String, Value)> {
        batch
            .into_iter()
            .map(|m| match m {
                Message::Event { name, payload } => (name, payload),
                Message::Skipped | Message::Ready(..) | Message::Latest(_) | Message::TrustedLatest(_) => {
                    panic!("a note is never handed out")
                }
                Message::Run(_) => ("run".into(), Value::Null),
                Message::Request(_) => ("request".into(), Value::Null),
                Message::Toast(..)
                | Message::Scoped { .. }
                | Message::Attachment(..)
                | Message::Removed(_)
                | Message::Registry(_)
                | Message::Local(..) => {
                    panic!("not an ordinary event")
                }
            })
            .collect()
    }

    #[test]
    fn only_the_events_the_window_takes_are_queued() {
        let (mailbox, mut inbox) = mailbox();
        for i in 0..10_000 {
            assert!(mailbox.event(event::PTY_OUTPUT, json!({ "id": "a", "data": i.to_string() })));
            assert!(mailbox.event("agents://changed", json!({})));
        }
        assert!(mailbox.run_on_ui(|| {}));
        let batch = futures::executor::block_on(inbox.next_batch(64)).unwrap();
        assert_eq!(events(batch), vec![("run".into(), Value::Null)]);
    }

    #[test]
    fn the_core_state_waits_once_and_the_newest_revision_wins() {
        let (mailbox, mut inbox) = mailbox();
        let at = |state: &str, revision: u64| json!({ "state": state, "revision": revision });
        mailbox.event(event::CORE_STATE, at("starting", 1));
        mailbox.run_on_ui(|| {});
        mailbox.event(event::CORE_STATE, at("up", 3));
        // Late: an older state sent after a newer one.
        mailbox.event(event::CORE_STATE, at("down", 2));
        let got = events(futures::executor::block_on(inbox.next_batch(64)).unwrap());
        // In the place of the first, with the newest's payload.
        assert_eq!(got, vec![(event::CORE_STATE.into(), at("up", 3)), ("run".into(), Value::Null)]);
        // Taken: the next one queues anew.
        mailbox.event(event::CORE_STATE, at("down", 4));
        let got = events(futures::executor::block_on(inbox.next_batch(64)).unwrap());
        assert_eq!(got, vec![(event::CORE_STATE.into(), at("down", 4))]);
    }

    #[test]
    fn a_state_of_a_core_since_replaced_does_not_outrank_the_new_cores() {
        let (mailbox, mut inbox) = mailbox();
        let at = |core: u64, revision: u64| json!({ "core": core, "revision": revision });
        // The old core's state 50 waits; the new core's first state, numbered
        // from 1 again, replaces it, and the old one's late state does not
        // replace that.
        mailbox.event(crate::status::event::POWER_STATE, at(1, 50));
        mailbox.event(crate::status::event::POWER_STATE, at(3, 1));
        mailbox.event(crate::status::event::POWER_STATE, at(1, 51));
        let got = events(futures::executor::block_on(inbox.next_batch(64)).unwrap());
        assert_eq!(got, vec![(crate::status::event::POWER_STATE.into(), at(3, 1))]);
    }

    #[test]
    fn a_batch_is_bounded_and_the_rest_waits_in_order() {
        let (mailbox, mut inbox) = mailbox();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..150 {
            let seen = seen.clone();
            mailbox.run_on_ui(move || seen.lock().unwrap().push(i));
        }
        let mut sizes = Vec::new();
        for _ in 0..3 {
            let batch = futures::executor::block_on(inbox.next_batch(64)).unwrap();
            sizes.push(batch.len());
            for m in batch {
                if let Message::Run(f) = m {
                    f()
                }
            }
        }
        assert_eq!(sizes, vec![64, 64, 22]);
        assert_eq!(*seen.lock().unwrap(), (0..150).collect::<Vec<_>>());
    }

    #[test]
    fn the_inbox_ends_with_the_last_mailbox() {
        let (mailbox, mut inbox) = mailbox();
        mailbox.run_on_ui(|| {});
        drop(mailbox);
        assert_eq!(futures::executor::block_on(inbox.next_batch(64)).map(|b| b.len()), Some(1));
        assert!(futures::executor::block_on(inbox.next_batch(64)).is_none());
    }
}
