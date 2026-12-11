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

use futures::channel::mpsc;
use futures::{FutureExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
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
    revision: Option<u64>,
    paths: SessionPaths,
    target_only: bool,
}

impl Attachment {
    pub(crate) const CHANGED: &str = "the core attachment changed; try again";

    pub(crate) fn capture(host: &Arc<dyn Host>) -> Self {
        Self { revision: host.attachment_revision(), paths: host.session_paths(), host: host.clone(), target_only: false }
    }

    /// Host-owned maintenance survives the relay loss it causes, but never
    /// follows the window to another selected target.
    pub(crate) fn for_target(host: &Arc<dyn Host>) -> Self {
        Self { target_only: true, ..Self::capture(host) }
    }

    pub(crate) fn ensure_current(&self) -> Result<(), String> {
        if self.host.attachment_current()
            && (self.target_only || self.host.attachment_revision() == self.revision)
            && self.host.session_paths() == self.paths
        {
            Ok(())
        } else {
            Err(Self::CHANGED.into())
        }
    }

    pub(crate) fn call(&self, cmd: &str, args: Value) -> Answer {
        let answer = self.ensure_current().map(|()| self.host.call_bound(self.revision, cmd, args));
        let scope = self.clone();
        Box::pin(async move {
            let result = answer?.await;
            scope.ensure_current()?;
            result
        })
    }

    pub(crate) fn send(&self, cmd: &str, args: Value) -> Result<(), String> {
        self.ensure_current()?;
        self.host.send_bound(self.revision, cmd, args)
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

    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.host, &other.host) && self.revision == other.revision && self.paths == other.paths
    }

    pub(crate) fn revision(&self) -> Option<u64> {
        self.revision
    }

    pub(crate) fn session_paths(&self) -> SessionPaths {
        self.paths
    }
}

/// A viewer snapshot and a check tied to its admitted folder and file name.
pub struct FileRead {
    pub contents: Value,
    pub modified: Option<Box<dyn Fn() -> Answer + Send + Sync>>,
}

/// Path rules come from the selected attachment, not from the machine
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

    fn offers_environments(&self) -> bool {
        false
    }

    /// A command answered off the window's thread: the future resolves when
    /// the answer is there, and the window waits for it on a task, never on
    /// its thread.
    fn call(&self, cmd: &str, args: Value) -> Answer;

    fn attachment_revision(&self) -> Option<u64> {
        None
    }

    fn call_bound(&self, _: Option<u64>, cmd: &str, args: Value) -> Answer {
        self.call(cmd, args)
    }

    fn read_text_file(self: Arc<Self>, path: String) -> Answer<FileRead> {
        let answer = self.call(cmd::READ_TEXT_FILE, serde_json::json!({ "path": path }));
        Box::pin(async move { Ok(FileRead { contents: answer.await?, modified: None }) })
    }

    /// Keystrokes, resizes and the window's own settings: handed over on the
    /// window's thread in the order they come, never answered. An error says
    /// the command could not be handed over at all.
    fn send(&self, cmd: &str, args: Value) -> Result<(), String>;

    fn send_bound(&self, _: Option<u64>, cmd: &str, args: Value) -> Result<(), String> {
        self.send(cmd, args)
    }

    /// Hands `session`'s output (`event::PTY_OUTPUT`) to `sink` from now on,
    /// in place of any sink before; None lets it go.
    fn route_output(&self, session: &str, sink: Option<Arc<dyn OutputSink>>);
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
}

/// The commands the window names.
pub mod cmd {
    /// `CoreStateDto` of the window's line to the core.
    pub const CORE_STATE: &str = "core_state";
    /// Stops the running core and starts one of this build: `{ revision }`,
    /// that of the state the window offered it on (`CoreState`). The host does
    /// nothing once the state has moved on from it.
    pub const CORE_RESTART: &str = "core_restart";
    /// Keeps the theme the person chose for the next start: `{ theme }`.
    /// Sent, so the choices reach the host in the order they were made.
    pub const SET_WINDOW_THEME: &str = "set_window_theme";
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
        ENSURE_CLAUDE_SESSION,
        ENSURE_CODEX_SESSION,
        KILL_SESSION,
        SESSION_MODES,
        SESSION_PROPERTIES,
        OPEN_SESSION_FOLDER,
        FOLDER_CHILDREN,
        WINDOW_STATE,
        FLUSH_WINDOW_STATE,
        LIST_ACCOUNTS,
        SESSIONS_META,
        SAVED_TITLE,
        WORKTREE_REMOVALS,
        READ_TEXT_FILE,
        OPEN_TEXT_FILE_FOLDER,
        OPEN_TEXT_FILE_EDITOR,
        PANE_REPOSITORY,
        OPEN_PANE_FOLDER,
    ];
    /// Sent, each one the host must take (held so by the same test).
    pub const SENT: &[&str] = &[SET_WINDOW_THEME, WRITE_SESSION, RESIZE_SESSION, SAVE_WINDOW_STATE];
}

/// The events the window listens to.
pub mod event {
    /// The line to the core changed: a `CoreStateDto` with its `revision`.
    pub const CORE_STATE: &str = "core://state";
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
    pub const DOCKER_GUARD_ASK: &str = "docker-guard://ask";

    /// Every event the inbox takes beside the desktop's and the status bar's
    /// (`desktop::event`, `status::event`); any other is dropped before it is
    /// queued (`wants`). A view that listens to a new event adds it here.
    pub const ALL: &[&str] =
        &[CORE_STATE, PTY_EXIT, PTY_INPUT_REFUSED, START_OVER, NOTIFY, STATE_SAVED, HELPERS, PTY_REMOVING, DOCKER_GUARD_ASK];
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
    Scoped {
        name: String,
        payload: Value,
        current: Box<dyn FnOnce() -> bool + Send>,
        _reservation: Option<Reservation>,
    },
    Attachment(Arc<dyn Host>),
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
    scoped: Arc<Mutex<(usize, usize)>>,
}

pub(crate) struct Reservation(Arc<Mutex<(usize, usize)>>, usize);

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut budget = self.0.lock().unwrap_or_else(|e| e.into_inner());
        budget.0 -= 1;
        budget.1 -= self.1;
    }
}

impl Mailbox {
    /// Bounds what a relay can leave with the UI, including the batch it is
    /// about to deliver. Recheck the attachment on delivery, not on dequeue.
    pub fn scoped_event(&self, name: &str, payload: Value, bytes: usize, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        let mut budget = self.scoped.lock().unwrap_or_else(|e| e.into_inner());
        if budget.0 >= 256 || bytes > (4 << 20) - budget.1 {
            return false;
        }
        budget.0 += 1;
        budget.1 += bytes;
        drop(budget);
        self.tx
            .unbounded_send(Message::Scoped {
                name: name.into(),
                payload,
                current: Box::new(current),
                _reservation: Some(Reservation(self.scoped.clone(), bytes)),
            })
            .is_ok()
    }

    pub fn attachment(&self, host: Arc<dyn Host>) -> bool {
        self.tx.unbounded_send(Message::Attachment(host)).is_ok()
    }

    /// Connection state is generated by the host. A full guest event
    /// queue must not suppress the host's report that it closed the link.
    pub fn attachment_state(&self, payload: Value, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        self.trusted_scoped_event(event::CORE_STATE, payload, current)
    }

    /// Host and native-core events retain their original reliable delivery.
    /// Untrusted guest input must use the separately budgeted queue.
    pub fn trusted_scoped_event(&self, name: &str, payload: Value, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        self.tx.unbounded_send(Message::Scoped { name: name.into(), payload, current: Box::new(current), _reservation: None }).is_ok()
    }

    /// Coalesce native state without charging exits or questions to the guest budget.
    pub fn native_event(&self, scope: (u64, u64), name: &str, payload: Value, current: impl FnOnce() -> bool + Send + 'static) -> bool {
        let Some(&key) = event::LATEST.iter().chain(crate::status::event::LATEST).find(|&&e| e == name) else {
            return self.trusted_scoped_event(name, payload, current);
        };
        // A newly selected target must not replace a note already ahead of
        // its own Attachment in the inbox.
        let key = (key, scope.0);
        let mut waiting = self.trusted_latest.lock().unwrap_or_else(|e| e.into_inner());
        let new_order = (scope.1, revision(&payload));
        let message = || Message::Scoped { name: name.into(), payload, current: Box::new(current), _reservation: None };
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
    rx: mpsc::UnboundedReceiver<Message>,
    latest: Latest,
    trusted_latest: TrustedLatest,
}

impl Inbox {
    /// Waits for a message, then takes those already behind it, `max` in all
    /// at most, so that one turn of the window's thread does a bounded amount
    /// of work. None once every mailbox is gone and everything was taken.
    pub(crate) async fn next_batch(&mut self, max: usize) -> Option<Vec<Message>> {
        let first = self.rx.next().await?;
        let mut batch = Vec::new();
        self.take(first, &mut batch);
        while batch.len() < max {
            match self.rx.next().now_or_never() {
                Some(Some(message)) => self.take(message, &mut batch),
                _ => break,
            }
        }
        Some(batch)
    }

    fn take(&self, message: Message, batch: &mut Vec<Message>) {
        match message {
            Message::Latest(name) => {
                if let Some(payload) = self.latest.lock().unwrap_or_else(|e| e.into_inner()).remove(name) {
                    batch.push(Message::Event { name: name.to_owned(), payload });
                }
            }
            Message::TrustedLatest(name) => {
                if let Some((_, event)) = self.trusted_latest.lock().unwrap_or_else(|e| e.into_inner()).remove(&name) {
                    batch.push(event);
                }
            }
            message => batch.push(message),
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
    let latest = Latest::default();
    let trusted_latest = TrustedLatest::default();
    (
        Mailbox { tx, latest: latest.clone(), trusted_latest: trusted_latest.clone(), scoped: Arc::default() },
        Inbox { rx, latest, trusted_latest },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(batch: Vec<Message>) -> Vec<(String, Value)> {
        batch
            .into_iter()
            .map(|m| match m {
                Message::Event { name, payload } => (name, payload),
                Message::Latest(_) | Message::TrustedLatest(_) => panic!("a note is never handed out"),
                Message::Run(_) => ("run".into(), Value::Null),
                Message::Request(_) => ("request".into(), Value::Null),
                Message::Scoped { .. } | Message::Attachment(_) => panic!("not an ordinary event"),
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
