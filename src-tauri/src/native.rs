//! The host of the window (crates/window): what answers the window's
//! commands and feeds it its events. The window asks by name, with camelCase
//! arguments, the names and arguments 0.19's WebView window used.
//!
//! - Session and settings commands (`corecmd::COMMANDS`) go to their target's core
//!   (corelink.rs `request`, `core_send`).
//! - One of the window's own goes through `OWN` (called) or `OWN_SENT`, a
//!   name to a function over the functions that do the work, its path
//!   arguments typed (boundary.rs) as they are read.
//! - The events sent to the UI (`emit::to_ui`) that the window listens to
//!   (`luna_window::event::ALL`) go into its inbox; the rest are dropped
//!   before they are serialized. A session's output goes to the sink the
//!   window routed for it (`Outputs`), if any, never through the inbox.
//!
//! - The desktop's services (the tray, notifications, the clipboard,
//!   pickers, the window's place, the updater) are native/desktop.rs's.
//! - The window's own state (its chats, boards and sidebar) is kept in
//!   `<data>/window/chats.json` as the window sends it, written synced, each
//!   write told back to the window (`event::STATE_SAVED`) and a failed one
//!   tried again; what can lose it is answered in native/state_file.rs. On
//!   the first start, with no such file, 0.19's chat list is read from a
//!   copy of the WebView's Local Storage (native/import.rs) and handed to
//!   the window to import.
//! - Window preferences and the editors' private drafts are in panels.rs.
//!   The recovery dialog's desktop commands are in dialogs.rs.
//!
//! Each call runs on a thread of its own: the window waits for the answer on
//! a task, never on its thread.

mod desktop;
mod dialogs;
mod environments;
pub(crate) mod files;
mod import;
mod pane_folder;
pub(crate) mod panels;
#[cfg(all(luna_test, windows))]
mod probe;
pub(crate) mod state_file;
mod target;

use crate::corecmd::{self, Lane};
use luna_window::identity::{Binding, Qualified, Target, GUEST_NOT_CONNECTED};
use luna_window::{Answer, Host, Mailbox, OutputSink, ThemePref};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

/// A command of the window's own.
type Command = fn(Value) -> Result<Value, String>;

/// Every command of the window's own it may call, by name.
const OWN: &[(&str, Command)] = &[
    ("core_state", |_| serde_json::to_value(crate::corelink::core_state()).map_err(|e| e.to_string())),
    ("core_restart", core_restart),
    ("window_state", window_state),
    ("flush_window_state", flush_window_state),
    (luna_window::cmd::READ_TEXT_FILE, files::read_text_file),
    (luna_window::cmd::OPEN_SESSION_FOLDER, files::open_session_folder),
    (luna_window::cmd::OPEN_TEXT_FILE_FOLDER, files::open_text_file_folder),
    (luna_window::cmd::OPEN_TEXT_FILE_EDITOR, files::open_text_file_editor),
    (luna_window::cmd::PANE_REPOSITORY, pane_folder::repository),
    (luna_window::cmd::OPEN_PANE_FOLDER, pane_folder::open),
    ("update_check", desktop::update_check),
    ("update_download", desktop::update_download),
    ("update_install", desktop::update_install),
    ("gsync_status", desktop::gsync_status),
    ("gsync_turn_off", desktop::gsync_turn_off),
];

/// Every command of the window's own it may send, by name: taken on the
/// window's thread, so each hands its work over and returns at once.
const OWN_SENT: &[(&str, Command)] = &[
    ("set_window_theme", set_window_theme),
    ("tray_awake", desktop::tray_awake),
    ("quit_refused", desktop::quit_refused),
    ("save_window_state", save_window_state),
];

/// The names of the window's own commands, for the capability map
/// (capability_map.rs).
#[cfg(test)]
pub(crate) fn own_commands() -> Vec<&'static str> {
    let own = OWN.iter().chain(OWN_SENT).chain(panels::OWN).chain(panels::OWN_SENT).chain(dialogs::OWN);
    let environment = environments::COMMANDS.iter().chain(environments::ROW_COMMANDS);
    own.map(|(cmd, _)| *cmd).chain(environment.map(|(cmd, _)| *cmd)).collect()
}

/// `{ revision }`: the link's state the restart was offered on.
fn core_restart(args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        revision: Option<u64>,
    }
    let Args { revision } = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    crate::corelink::core_restart(revision);
    Ok(Value::Null)
}

/// Answers one of the window's commands. Blocks for as long as it takes.
pub(crate) fn dispatch(cmd: &str, args: Value) -> Result<Value, String> {
    dispatch_on(cmd, args, None)
}

fn dispatch_on(cmd: &str, args: Value, selected: Option<&mut Binding>) -> Result<Value, String> {
    if environments::handles(cmd) {
        return environments::dispatch(crate::corelink::native_binding().revision.unwrap_or_default(), cmd, args)
            .expect("known environment command");
    }
    match corecmd::lane(cmd) {
        // The window's look at the sessions gives up after `POLL_TIMEOUT`
        // and asks again: its request is given up then too, so a core that
        // stopped answering piles up no threads behind it.
        Some(Lane::Call) if cmd == luna_window::cmd::SESSIONS_META => {
            crate::corelink::request_within(cmd.to_owned(), args, Some(luna_window::workspace::POLL_TIMEOUT), selected)
        }
        // The same for the status bar's look at the orphans, given up after
        // `SCAN_TIMEOUT`.
        Some(Lane::Call) if cmd == luna_window::status::cmd::ORPHAN_SESSIONS => {
            crate::corelink::request_within(cmd.to_owned(), args, Some(luna_window::status::SCAN_TIMEOUT), selected)
        }
        // An update's stop of the sessions answers with the core that
        // stopped them, which the install is then held to, and is asked
        // again of that core where its connection ended first; a call off
        // ends that.
        Some(Lane::Call) if cmd == luna_window::status::cmd::STOP_ALL_SESSIONS => crate::corelink::stop_all_sessions(cmd.to_owned(), args),
        Some(Lane::Call) if cmd == luna_window::status::cmd::UPDATE_CALLED_OFF => crate::corelink::call_off_update(cmd.to_owned(), args),
        Some(Lane::Call) => panels::adapt_core_call(&panels::drafts_for(None), cmd, args, |args| {
            crate::corelink::request_within(cmd.to_owned(), args, None, selected)
        }),
        Some(Lane::Send) => Err(format!("{cmd} is sent, not called")),
        None => match OWN.iter().chain(panels::OWN).chain(dialogs::OWN).find(|(c, _)| *c == cmd) {
            Some((_, f)) => f(args),
            None => Err(format!("the window has no command {cmd}")),
        },
    }
}

#[derive(Clone, Default)]
pub(crate) struct NativeHost {
    guest: Option<target::Guest>,
}

impl Host for NativeHost {
    fn call(&self, cmd: &str, args: Value) -> Answer {
        let binding = self.binding();
        // Persistence belongs to the target even between connections.
        let target_local = matches!(cmd, "core_state" | "window_state" | "flush_window_state");
        // An update's stop is independently held to its confirmed CoreId.
        // It intentionally rejoins that core if its connection goes away.
        let binds = !target_local
            && (self.guest.is_some()
                || environments::handles(cmd)
                || cmd == "write_account_config_checked"
                || (binding.revision.is_some()
                    && corecmd::lane(cmd).is_some()
                    && !matches!(cmd, "stop_all_sessions" | "update_called_off")));
        self.call_on(binding, binds, cmd, args)
    }

    fn call_bound(&self, binding: &Binding, cmd: &str, args: Value) -> Answer {
        self.call_on(binding.clone(), true, cmd, args)
    }

    fn binding(&self) -> Binding {
        match &self.guest {
            Some(guest) => (guest.binding)(),
            None => crate::corelink::native_binding(),
        }
    }

    fn read_text_file(self: Arc<Self>, path: String) -> Answer<luna_window::FileRead> {
        if self.guest.is_some() {
            // The environment's own core reads it, and answers the check too,
            // over the link the file was asked on. Neither ever turns to this
            // PC's reader: the path names nothing here.
            let binding = self.binding();
            let read = self.call_on(binding.clone(), true, luna_window::cmd::READ_GUEST_TEXT_FILE, json!({ "path": path }));
            return Box::pin(async move {
                let contents = read.await.map_err(guest_file_error)?;
                let modified =
                    move || self.call_on(binding.clone(), true, luna_window::cmd::GUEST_TEXT_FILE_MODIFIED, json!({ "path": path }));
                Ok(luna_window::FileRead { contents, modified: Some(Box::new(modified)) })
            });
        }
        off_thread(luna_window::cmd::READ_TEXT_FILE, move || {
            self.check_current()?;
            let mut read = files::read_watched(&path)?;
            if let Some(modified) = read.modified.take() {
                read.modified = Some(Box::new(move || {
                    if self.check_current().is_err() {
                        Box::pin(async { Err("the core attachment changed".into()) })
                    } else {
                        modified()
                    }
                }));
            }
            Ok(read)
        })
    }

    fn send(&self, cmd: &str, args: Value) -> Result<(), String> {
        let binding = self.binding();
        self.send_on(&binding, cmd != "save_window_state" && (self.guest.is_some() || corecmd::lane(cmd).is_some()), cmd, args)
    }

    fn send_bound(&self, binding: &Binding, cmd: &str, args: Value) -> Result<(), String> {
        self.send_on(binding, true, cmd, args)
    }

    fn session_paths(&self) -> luna_window::SessionPaths {
        match &self.guest {
            Some(guest) => luna_window::SessionPaths::GuestLinux(guest.generation),
            None => luna_window::SessionPaths::ThisPc,
        }
    }

    fn route_output(&self, session: &str, sink: Arc<dyn OutputSink>) {
        match &self.guest {
            Some(guest) => guest.outputs.route(session, sink),
            None => {
                if let Some(outputs) = environments::native_outputs() {
                    outputs.route(session, sink);
                }
            }
        }
    }

    fn unroute_output(&self, session: &str, sink: &Arc<dyn OutputSink>) {
        match &self.guest {
            Some(guest) => guest.outputs.unroute(session, sink),
            None => {
                if let Some(outputs) = environments::native_outputs() {
                    outputs.unroute(session, sink);
                }
            }
        }
    }

    fn attachment_current(&self) -> bool {
        environments::attached(&self.binding())
    }

    fn pending_removal(&self) -> Option<futures::channel::oneshot::Receiver<()>> {
        environments::pending_removal(&self.binding())
    }

    #[cfg(luna_test)]
    fn test_tray_quit(&self) {
        if self.guest.is_none() {
            desktop::quit();
        }
    }

    #[cfg(luna_test)]
    fn test_drop_link(&self) {
        crate::corelink::drop_test_link();
    }

    #[cfg(all(luna_test, windows))]
    fn probe_signin(&self, challenge: &str, submit: bool) -> io::Result<Option<String>> {
        if self.guest.is_none() || !self.attachment_current() || !crate::background() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        probe::handoff(&crate::paths::data_dir(), challenge, submit)
    }

    fn offers_environments(&self) -> bool {
        environments::enabled()
    }
}

/// What the viewer says of the link's own refusals. The rest is the
/// environment's word on the file.
fn guest_file_error(error: String) -> String {
    if error.starts_with(crate::corelink::NO_ANSWER) {
        "The environment did not answer in time.".into()
    } else if error.starts_with(crate::corelink::INVALID_REPLY) {
        "The environment's answer is not one Luna can show.".into()
    } else if error == GUEST_NOT_CONNECTED {
        "The environment is not connected.".into()
    } else {
        error
    }
}

impl NativeHost {
    fn call_on(&self, binding: Binding, bound: bool, cmd: &str, args: Value) -> Answer {
        let what = cmd.to_owned();
        let host = self.clone();
        let receiver = self.clone();
        let mut expected = binding.clone();
        let revision = binding.revision;
        let work = move |selected: &mut Binding| {
            host.check_current()?;
            if !host.binding().same_target(&binding) {
                return Err("the core attachment changed".into());
            }
            if environments::handles(&what) {
                // A confirmed shutdown records a stale-link refusal in the
                // registry. Its own admission still requires the captured revision.
                let shutdown = matches!(what.as_str(), "environment_stop" | "environment_remove");
                if host.guest.is_some() || (!shutdown && host.binding() != binding) {
                    return Err("Environment management requires the current This PC link.".into());
                }
                return crate::corelink::for_native_attachment(Some(revision), || {
                    environments::dispatch(revision.unwrap_or_default(), &what, args).expect("known environment command")
                });
            }
            if bound && host.binding() != binding {
                return Err("the core attachment changed".into());
            }
            if let Some(guest) = &host.guest {
                // A start or answer cannot borrow a future hello. The
                // workspace asks for its initial reads again on "up".
                if binding.incarnation.is_none() && (corecmd::lane(&what).is_some() || what == "write_account_config_checked") {
                    return Err(GUEST_NOT_CONNECTED.into());
                }
                return match what.as_str() {
                    "core_state" => environments::guest_state(guest.generation),
                    _ => match environments::workspace_call(&guest.id, guest.generation, &what) {
                        Some(answer) => answer,
                        None => {
                            let _time = if what == luna_window::guest_attachment::COMMAND {
                                let activity = match args["op"].as_str() {
                                    Some("begin" | "begin_short") => Some("begin"),
                                    Some("chunk") => Some("chunk"),
                                    Some("publish") => Some("publish"),
                                    _ => None,
                                };
                                activity.map(|activity| crate::diagnostics::time("attachment-wait", activity))
                            } else {
                                None
                            };
                            guest.call(&binding, &what, args, dispatch)
                        }
                    },
                };
            }
            if what == "flush_window_state" {
                return flush_window_state_for(0);
            }
            crate::corelink::for_native_attachment(bound.then_some(revision), || dispatch_on(&what, args, (!bound).then_some(selected)))
        };
        let answer = off_thread(cmd, move || {
            let result = work(&mut expected);
            Ok((expected, result))
        });
        Box::pin(async move {
            let (expected, result) = answer.await?;
            receiver.check_current()?;
            // A startup read acquires its connection on the worker.
            let acquired = revision.is_none() && expected.revision.is_some();
            if (bound || acquired) && receiver.binding() != expected {
                return Err("the core attachment changed".into());
            }
            result
        })
    }

    fn send_on(&self, binding: &Binding, bound: bool, cmd: &str, args: Value) -> Result<(), String> {
        use luna_window::diagnostics::{doing, Activity};
        let _activity = doing(if cmd == "save_window_state" { Activity::SaveState } else { Activity::SendCommand });
        let revision = binding.revision;
        let _writes = matches!(cmd, "save_window_state" | "set_library_draft" | "set_account_config_draft")
            .then(|| environments::WRITES.lock().unwrap_or_else(|e| e.into_inner()));
        self.check_current()?;
        if bound && self.binding() != *binding {
            return Err("the core attachment changed".into());
        }
        if let Some(guest) = &self.guest {
            if cmd == "save_window_state" {
                return environments::workspace_save(&guest.id, guest.generation, args);
            }
            return guest.send(binding, cmd, args, |cmd| OWN_SENT.iter().chain(panels::OWN_SENT).find(|(c, _)| *c == cmd).map(|(_, f)| *f));
        }
        if cmd == "save_window_state" {
            return save_window_state_for(0, args).map(drop);
        }
        match OWN_SENT.iter().chain(panels::OWN_SENT).find(|(c, _)| *c == cmd) {
            Some((_, f)) => f(args).map(drop),
            None => crate::corelink::for_native_attachment(bound.then_some(revision), || crate::corelink::core_send(cmd.to_owned(), args)),
        }
    }

    fn check_current(&self) -> Result<(), String> {
        if self.attachment_current() {
            Ok(())
        } else {
            Err("the core attachment changed".into())
        }
    }
}

fn off_thread<T: Send + 'static>(cmd: &str, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Answer<T> {
    let (tx, rx) = futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new().name("luna-window-call".into()).spawn(move || {
        let _ = tx.send(work());
    });
    let cmd = cmd.to_owned();
    Box::pin(async move {
        spawned.map_err(|e| format!("cannot run {cmd}: {e}"))?;
        rx.await.unwrap_or_else(|_| Err(format!("{cmd} ended without an answer")))
    })
}

/// The sinks the window routed sessions' output to (`Host::route_output`),
/// by session id. Fed on the thread that reads the core's events (corelink.rs
/// `hold`), each chunk handed to its sink there: a session's output never
/// waits in the window's inbox, nor holds up what waits there.
#[derive(Default)]
struct Outputs {
    target: Target,
    sinks: Mutex<HashMap<Qualified<String>, Arc<dyn OutputSink>>>,
    budget: luna_window::OutputBudget,
}

impl Outputs {
    fn new(inbox: &Mailbox, target: Target) -> Self {
        Self { budget: inbox.output_budget(&target), target, sinks: Mutex::default() }
    }

    fn route(&self, session: &str, sink: Arc<dyn OutputSink>) {
        let mut sinks = self.sinks.lock().unwrap_or_else(|e| e.into_inner());
        sinks.insert(Qualified(self.target.clone(), session.to_owned()), sink);
    }

    /// Lets `session`'s route go while it still leads to `sink`: another may
    /// have taken its place.
    fn unroute(&self, session: &str, sink: &Arc<dyn OutputSink>) {
        self.forget(&Qualified(self.target.clone(), session.to_owned()), sink);
    }

    fn forget(&self, key: &Qualified<String>, sink: &Arc<dyn OutputSink>) {
        let mut sinks = self.sinks.lock().unwrap_or_else(|e| e.into_inner());
        if sinks.get(key).is_some_and(|s| Arc::ptr_eq(s, sink)) {
            sinks.remove(key);
        }
    }

    #[cfg(test)]
    fn any(&self) -> bool {
        !self.sinks.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    #[cfg(test)]
    fn feed(&self, payload: &Value) {
        self.feed_at(payload, &Binding::default());
    }

    /// A pane that falls behind never takes down the reader.
    fn feed_at(&self, payload: &Value, origin: &Binding) {
        let (Some(id), Some(data)) = (payload.get("id").and_then(Value::as_str), payload.get("data").and_then(Value::as_str)) else {
            return;
        };
        let offset = payload.get("offset").and_then(Value::as_u64);
        let key = Qualified(origin.target.clone(), id.to_owned());
        let sink = self.sinks.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
        let Some(sink) = sink else { return };
        let Some(charge) = self.budget.reserve(data.len()) else {
            sink.dropped(data.len(), offset, origin.revision);
            return;
        };
        use luna_window::diagnostics::keys;
        let timing = keys::tracking().then(|| keys::Arrival { timing: keys::Timing::from_payload(payload), at: keys::now_us() });
        if !sink.metered_timed(data.as_bytes(), offset, origin.revision, Some(charge), timing) {
            self.forget(&key, &sink);
        }
    }
}

pub(crate) use environments::{native_event, native_reader, native_state};

/// What the native window keeps of its own between runs, in
/// `<data>/window.json`: the core's settings (settings.rs) are not the
/// window's to write.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct WindowSettings {
    theme: ThemePref,
    /// Beside it, what the page keeps in its local storage (panels.rs).
    #[serde(flatten)]
    prefs: panels::WindowPrefs,
}

fn settings_file() -> PathBuf {
    crate::paths::data_dir().join("window.json")
}

/// `window.json` as it is kept, each key held to what it reads as
/// (`WindowSettings`), so one that does not read costs only itself. A key
/// that is there was written by a choice made in this window, or taken by
/// the import (panels.rs `import_window_prefs`); one that is not still
/// stands at its default. No file is an empty one; one that is there and
/// cannot be read is an error, so nothing is written over it.
fn read_kept() -> io::Result<serde_json::Map<String, Value>> {
    read_kept_at(&settings_file())
}

fn private_kept_at(file: &std::path::Path) -> io::Result<serde_json::Map<String, Value>> {
    const MAX: u64 = 1 << 20;
    Ok(crate::secret::read_own_private(file, MAX)?.map_or_else(Default::default, |bytes| kept_of(&bytes)))
}

fn read_kept_at(file: &std::path::Path) -> io::Result<serde_json::Map<String, Value>> {
    if let Ok(kept) = private_kept_at(file) {
        return Ok(kept);
    }
    match std::fs::read(file) {
        Ok(bytes) => {
            let mut kept = kept_of(&bytes);
            // Legacy settings may still supply ordinary preferences. A read
            // or unrelated write must never adopt an executable from them.
            kept.remove("editor");
            Ok(kept)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
        Err(e) => Err(e),
    }
}

/// What this build writes as `window.json`'s `version`: each key there was
/// chosen (`read_kept`). The 0.20.0 window wrote none, and wrote every key
/// at each write, those never chosen at their defaults.
const SETTINGS_VERSION: u64 = 2;

/// The keys of `window.json`'s bytes that read (`read_kept`), an object's
/// each of its own, so a box that does not read leaves the other. Bytes
/// that are no JSON object are none: no Luna could read anything of them.
/// In a file of 0.20.0's (no `version`), a key at its default is no choice,
/// and is let go of.
fn kept_of(bytes: &[u8]) -> serde_json::Map<String, Value> {
    let Ok(Value::Object(file)) = serde_json::from_slice::<Value>(bytes) else { return serde_json::Map::new() };
    let one = |key: &str, value: Value| Value::Object(serde_json::Map::from_iter([(key.to_owned(), value)]));
    let reads = |v: Value| serde_json::from_value::<WindowSettings>(v).is_ok();
    let legacy = file.get("version").is_none();
    let defaults = serde_json::to_value(WindowSettings::default()).unwrap_or_default();
    let mut kept = serde_json::Map::new();
    for (key, value) in file {
        let default = defaults.get(&key).filter(|_| legacy);
        let value = match value {
            Value::Object(fields) => {
                let fields: serde_json::Map<String, Value> = fields
                    .into_iter()
                    .filter(|(f, v)| reads(one(&key, one(f, v.clone()))) && default.and_then(|d| d.get(f)) != Some(v))
                    .collect();
                if fields.is_empty() {
                    continue;
                }
                Value::Object(fields)
            }
            value if reads(one(&key, value.clone())) && default != Some(&value) => value,
            _ => continue,
        };
        kept.insert(key, value);
    }
    kept
}

fn read_settings() -> WindowSettings {
    serde_json::from_value(Value::Object(read_kept().unwrap_or_default())).unwrap_or_default()
}

/// The theme the person chose last; the system's when none was, or the file
/// cannot be read.
pub(crate) fn theme() -> ThemePref {
    read_settings().theme
}

/// `{ theme }`, sent on the window's thread: handed to the one writer
/// (`theme_writer`), so a later choice is never overwritten by an earlier one.
fn set_window_theme(args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        theme: ThemePref,
    }
    let Args { theme } = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    theme_writer().put(theme);
    Ok(Value::Null)
}

fn write_theme(theme: &ThemePref) -> Result<(), String> {
    update_settings(|kept| {
        kept.insert("theme".into(), json!(theme));
    })
    .map_err(|e| format!("cannot keep the theme: {e}"))
}

/// `window.json` read, changed and written, one change at a time: the
/// theme's writer and the preferences' each run on a thread of their own,
/// and the import on its call's. Each writes its own keys alone, so a key
/// not written stays absent (`read_kept`).
fn update_settings(change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<(), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    update_settings_at(&settings_file(), change)
}

fn update_settings_at(file: &std::path::Path, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<(), String> {
    let mut kept = read_kept_at(file).map_err(|e| format!("{} could not be read, and is not written over: {e}", file.display()))?;
    change(&mut kept);
    kept.remove("frostedTitleBar");
    kept.insert("version".into(), SETTINGS_VERSION.into());
    let json = serde_json::to_vec_pretty(&kept).map_err(|e| e.to_string())?;
    crate::secret::write_private_synced(file, &json).map_err(|e| e.to_string())
}

fn theme_writer() -> &'static Arc<Writer<ThemePref>> {
    static WRITER: OnceLock<Arc<Writer<ThemePref>>> = OnceLock::new();
    WRITER.get_or_init(|| Writer::new("theme", write_theme))
}

/// How long quitting waits for the last theme chosen to be written.
const THEME_DRAIN: Duration = Duration::from_secs(2);

/// One writer of a value where only the latest counts, off the caller's
/// thread: each value put is numbered after the one before and replaces any
/// not written yet, and one thread writes them in turn, so an earlier value is
/// never written after a later one. A write that fails is logged and tried
/// again, `RETRY_FIRST` later and twice as long each time up to `RETRY_MAX`,
/// until it is written: the wait is the writer's, not the value's, so a
/// newer value put meanwhile waits it out too (a burst of changes on a disk
/// that fails is no burst of writes) and only a write that succeeds starts
/// it over. A value counts as done only once written. `flush` has the
/// latest tried now, the wait cut short, and says whether it was written;
/// `told`, where given, hears of every attempt.
struct Writer<T> {
    what: &'static str,
    slot: Mutex<Slot<T>>,
    changed: Condvar,
    write: Box<WriteValue<T>>,
    told: Option<fn(&T, &Result<(), String>)>,
}

type WriteValue<T> = dyn Fn(&T) -> Result<(), String> + Send + Sync;

struct Slot<T> {
    /// The latest value put and its number, while it waits to be written.
    next: Option<(u64, T)>,
    /// The number of the latest value put, and of the latest written.
    put: u64,
    done: u64,
    /// Why the last attempt failed, until one succeeds.
    failed: Option<String>,
    /// The attempts made, and the number of the value the last failed one
    /// was of: `flush` waits for an attempt at the latest.
    attempts: u64,
    failed_of: u64,
    /// `flush` asks for an attempt now: the wait after a failure is cut
    /// short.
    hurry: bool,
    /// The writing thread runs; the first `put` starts it.
    running: bool,
    retired: bool,
}

/// How long a failed write waits before it is tried again, at first and at
/// most.
const RETRY_FIRST: Duration = Duration::from_millis(500);
const RETRY_MAX: Duration = Duration::from_secs(10);

impl<T: Send + 'static> Writer<T> {
    fn new(what: &'static str, write: impl Fn(&T) -> Result<(), String> + Send + Sync + 'static) -> Arc<Writer<T>> {
        Self::new_told(what, write, None)
    }

    fn new_told(
        what: &'static str,
        write: impl Fn(&T) -> Result<(), String> + Send + Sync + 'static,
        told: Option<fn(&T, &Result<(), String>)>,
    ) -> Arc<Writer<T>> {
        let slot =
            Slot { next: None, put: 0, done: 0, failed: None, attempts: 0, failed_of: 0, hurry: false, running: false, retired: false };
        Arc::new(Writer { what, slot: Mutex::new(slot), changed: Condvar::new(), write: Box::new(write), told })
    }

    /// One attempt at `value`, told.
    fn attempt(&self, value: &T) -> Result<(), String> {
        let _time = crate::diagnostics::time("file-save", self.what);
        let wrote = (self.write)(value);
        if let Some(told) = self.told {
            told(value, &wrote);
        }
        wrote
    }

    /// Hands `value` over to be written; returns at once.
    fn put(self: &Arc<Self>, value: T) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        slot.put += 1;
        slot.next = Some((slot.put, value));
        if !slot.running {
            let writer = Arc::clone(self);
            let name = format!("luna-{}-writer", self.what);
            slot.running = std::thread::Builder::new().name(name).spawn(move || writer.run()).is_ok();
            if !slot.running {
                // No thread to write it: written here, once, as it was put.
                let (n, value) = slot.next.take().expect("just put");
                let wrote = self.attempt(&value);
                self.finish(&mut slot, n, wrote);
                return;
            }
        }
        self.changed.notify_all();
    }

    /// After the last flush a discarded guest workspace no longer needs a waiting thread.
    fn retire(&self) {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).retired = true;
        self.changed.notify_all();
    }

    fn run(&self) {
        let mut wait = RETRY_FIRST;
        // The value whose write failed, while no newer one has come.
        let mut again: Option<(u64, T)> = None;
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            // One whose writes keep failing ends here too.
            if slot.retired {
                return;
            }
            if again.is_none() {
                slot = self.changed.wait_while(slot, |s| !s.retired && s.next.is_none()).unwrap_or_else(|e| e.into_inner());
                if slot.retired {
                    return;
                }
            }
            // A newer value replaces the one that failed.
            let (n, value) = match slot.next.take() {
                Some(newer) => {
                    again = None;
                    newer
                }
                None => match again.take() {
                    Some(failed) => failed,
                    None => continue,
                },
            };
            slot.hurry = false;
            drop(slot);
            let wrote = self.attempt(&value);
            slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            let failed = wrote.is_err();
            self.finish(&mut slot, n, wrote);
            if !failed {
                wait = RETRY_FIRST;
                continue;
            }
            again = Some((n, value));
            // The writer's wait, whatever comes meanwhile; `flush` cuts it short.
            let (waited, _) = self.changed.wait_timeout_while(slot, wait, |s| !s.hurry).unwrap_or_else(|e| e.into_inner());
            slot = waited;
            wait = (wait * 2).min(RETRY_MAX);
        }
    }

    /// Value `n` was written, or failed: a failure is logged once until the
    /// reason changes, and leaves `done` as it was.
    fn finish(&self, slot: &mut Slot<T>, n: u64, wrote: Result<(), String>) {
        slot.attempts += 1;
        match wrote {
            Ok(()) => {
                slot.done = slot.done.max(n);
                slot.failed = None;
            }
            Err(e) => {
                if slot.failed.as_ref() != Some(&e) {
                    crate::log::warn("window", &format!("{}: {e}", self.what));
                }
                slot.failed = Some(e);
                slot.failed_of = n;
            }
        }
        self.changed.notify_all();
    }

    /// Has the latest value put tried now, a writer waiting after a failure
    /// woken, and waits `within` at most until it is written or an attempt
    /// at it made since fails: why not, if it was not written.
    fn flush(&self, within: Duration) -> Result<(), String> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot.done >= slot.put {
            return Ok(());
        }
        if !slot.running {
            // No thread to try it again: `put` tried it once already.
            return Err(slot.failed.clone().unwrap_or_else(|| "not written".into()));
        }
        let seen = slot.attempts;
        slot.hurry = true;
        self.changed.notify_all();
        let (slot, _) = self
            .changed
            .wait_timeout_while(slot, within, |s| s.done < s.put && !(s.attempts > seen && s.failed_of == s.put))
            .unwrap_or_else(|e| e.into_inner());
        if slot.done >= slot.put {
            Ok(())
        } else {
            Err(slot.failed.clone().unwrap_or_else(|| format!("not written within {} s", within.as_secs())))
        }
    }
}

/// `{ saved, kept, aside, readError, old, oldError }` (luna_window's
/// `cmd::WINDOW_STATE`): the chat list kept, or, where there is none (or
/// one whose import failed and was left empty), what 0.19's window kept
/// (native/state_file.rs). One read at a time: a Retry's read never runs
/// beside another, nor an import's copy beside the one that clears what
/// copies a run before left behind, which is done once, at the first read
/// (`import::clean_up`).
fn window_state(_: Value) -> Result<Value, String> {
    static READ: Mutex<bool> = Mutex::new(false);
    let mut cleaned = READ.lock().unwrap_or_else(|e| e.into_inner());
    let data = crate::paths::data_dir();
    if !*cleaned {
        import::clean_up(&data);
        *cleaned = true;
    }
    Ok(state_file::load(&data, || import::read_webview_storage(&data)))
}

/// How long `flush_window_state` waits for the chat list to be written.
const QUIT_FLUSH: Duration = Duration::from_secs(5);

/// `{}` (luna_window's `cmd::FLUSH_WINDOW_STATE`), as the window quits: the
/// latest state it sent written now, a writer waiting after a failure woken;
/// `{ seq }`, the newest state written, or why not, where it was not. The
/// window quits on that only if `seq` is the newest it sent: a state sent
/// after this flush finished is not covered by it.
fn flush_window_state(_: Value) -> Result<Value, String> {
    flush_window_state_for(0)
}

fn flush_window_state_for(generation: u64) -> Result<Value, String> {
    environments::flush_workspaces(QUIT_FLUSH)?;
    Ok(json!({ "seq": WRITTEN_SEQ.for_attachment(generation) }))
}

#[derive(Default)]
struct Written(Mutex<(u64, u64)>);

impl Written {
    const fn new() -> Self {
        Self(Mutex::new((0, 0)))
    }

    fn record(&self, save: &Save) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = (save.generation, save.seq);
    }

    fn for_attachment(&self, generation: u64) -> u64 {
        let (owner, seq) = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        if owner == generation {
            seq
        } else {
            0
        }
    }
}

static WRITTEN_SEQ: Written = Written::new();

/// Flushes what the window's writers hold, as an update's setup is about to
/// close Luna (the installer's Restart Manager ends it): the chat list, the
/// theme, the window's place, the preferences and the editors' drafts,
/// each tried, the first failure said.
fn flush_for_install() -> Result<(), String> {
    let chats = environments::flush_workspaces(QUIT_FLUSH).map_err(|e| format!("the chat list: {e}"));
    let theme = theme_writer().flush(THEME_DRAIN).map_err(|e| format!("the theme: {e}"));
    let place = desktop::flush_placement(THEME_DRAIN).map_err(|e| format!("the window's place: {e}"));
    let prefs = panels::prefs_writer().flush(panels::PREFS_DRAIN).map_err(|e| format!("the preferences: {e}"));
    let drafts = panels::flush_drafts(panels::PREFS_DRAIN).map_err(|e| format!("the editor drafts: {e}"));
    chats.and(theme).and(place).and(prefs).and(drafts)
}

/// One state the window sent, by its number (`seq`).
#[derive(Deserialize)]
struct Save {
    #[serde(default)]
    seq: u64,
    text: String,
    #[serde(skip)]
    generation: u64,
}

/// `{ text, seq }`, sent on the window's thread: handed to the one writer
/// (`state_writer`), so a later state is never overwritten by an earlier one.
fn save_window_state(args: Value) -> Result<Value, String> {
    save_window_state_for(0, args)
}

fn save_window_state_for(generation: u64, args: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        text: String,
        #[serde(default)]
        seq: u64,
    }
    let Args { text, seq } = serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))?;
    state_writer().put(Save { seq, text, generation });
    Ok(Value::Null)
}

fn write_state(save: &Save) -> Result<(), String> {
    // A smoke run's failing disk: the test build's writes fail while this
    // file is in the window's folder.
    #[cfg(luna_test)]
    if crate::paths::data_dir().join(state_file::DIR).join("test-fail-saves").exists() {
        return Err("cannot keep the chat list: failing on purpose (test build)".into());
    }
    state_file::write(&crate::paths::data_dir(), &save.text).map_err(|e| format!("cannot keep the chat list: {e}"))?;
    WRITTEN_SEQ.record(save);
    Ok(())
}

/// Each attempt told to the window, which says so while the list is not
/// saved.
fn tell_saved(save: &Save, wrote: &Result<(), String>) {
    environments::tell_saved(save, wrote);
}

fn state_writer() -> &'static Arc<Writer<Save>> {
    static WRITER: OnceLock<Arc<Writer<Save>>> = OnceLock::new();
    WRITER.get_or_init(|| Writer::new_told("chat list", write_state, Some(tell_saved)))
}

/// How long the session's end and the app's quit wait for the chat list,
/// and then for the other writers together (`drain_writers`).
const CHATS_DRAIN: Duration = Duration::from_secs(2);
const OTHERS_DRAIN: Duration = Duration::from_secs(2);

pub(crate) fn quit_names() -> Vec<String> {
    environments::quit_names()
}

/// The last flush, on the explicit Quit connection once admission is
/// closed. There is also a best-effort drain for a missing native core.
pub(crate) fn flush_for_quit() -> bool {
    drain_writers(CHATS_DRAIN, OTHERS_DRAIN).is_ok()
}

/// Writes what the host holds of the window's: the chat list first, then the
/// theme, the window's place, the preferences and the editors' drafts
/// together, each given `others` (so the whole takes `chats + others` at
/// most). Ok, or what was
/// not written and why, each logged.
fn drain_writers(chats: Duration, others: Duration) -> Result<(), String> {
    let mut failed = Vec::new();
    if let Err(why) = environments::flush_workspaces(chats) {
        crate::log::error("window", &format!("the chat list's last change was not saved: {why}"));
        failed.push(format!("the chat list: {why}"));
    }
    let rest: [(&str, fn(Duration) -> Result<(), String>); 4] = [
        ("the theme", |d| theme_writer().flush(d)),
        ("the window's place", desktop::flush_placement),
        ("the preferences", |d| panels::prefs_writer().flush(d)),
        ("the editor drafts", panels::flush_drafts),
    ];
    let results: Vec<(&str, Result<(), String>)> = std::thread::scope(|s| {
        let running: Vec<_> = rest.iter().map(|&(what, flush)| (what, s.spawn(move || flush(others)))).collect();
        running.into_iter().map(|(what, t)| (what, t.join().unwrap_or_else(|_| Err("its flush panicked".into())))).collect()
    });
    for (what, result) in results {
        if let Err(why) = result {
            crate::log::warn("window", &format!("{what} was not written: {why}"));
            failed.push(format!("{what}: {why}"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}

/// The Windows session ends (sysmenu.rs, on the window's thread, before the
/// message goes on to gpui): what the writers hold, written now. Their
/// values are the window's last ones handed over, kept by the host, so this
/// needs nothing of gpui, which may be in the middle of an update and unable
/// to run the app's quit at all. A change the window still held back for
/// the gap between writes (`GAP`, half a second; the chats themselves are
/// sent at once) is written only if gpui's quit runs.
pub(crate) fn drain_at_session_end() -> Result<(), String> {
    drain_writers(CHATS_DRAIN, OTHERS_DRAIN)
}

/// The window's app has begun to quit (`run`'s `on_quit`).
static QUITTING: AtomicBool = AtomicBool::new(false);

pub(crate) fn quitting() -> bool {
    QUITTING.load(Ordering::Acquire)
}

/// What gpui logs, as an error, when the window's platform window is
/// destroyed after its app is released: it sends the resize and move
/// messages of its own teardown to callbacks that find no app (gpui's
/// window.rs, `on_resize` and `on_moved`). They belong to every quit and
/// say nothing went wrong, so a quit does not log them; the same words
/// before it do.
fn is_teardown_noise(message: &str) -> bool {
    quitting()
        && message.ends_with(": app was released")
        && (message.starts_with("handling resize for window ") || message.starts_with("handling move for window "))
}

/// gpui's and the window's own warnings and errors, into Luna's log, and the
/// window's information too: its refusals are that. The information of gpui and
/// the crates under it stays out.
struct ToLunaLog;

fn bridged(level: log_facade::Level, target: &str) -> bool {
    level <= log_facade::Level::Warn
        || (level == log_facade::Level::Info && (target == "luna_window" || target.starts_with("luna_window::")))
}

#[test]
fn only_the_windows_own_information_is_bridged() {
    use log_facade::Level::{Debug, Info, Warn};
    assert!(bridged(Warn, "gpui"));
    assert!(bridged(Info, "luna_window::panels"));
    assert!(!bridged(Info, "gpui_platform_windows::events"));
    assert!(!bridged(Info, "gpui_renderer_d3d11::directx_renderer"));
    assert!(!bridged(Info, ""));
    assert!(!bridged(Info, "luna_window_other"));
    assert!(!bridged(Debug, "luna_window::term::parser"));
}

// GPUI's Windows GetCursorPos call requires the input desktop. A locked
// workstation or secure desktop may deny access until input returns.
#[cfg(windows)]
fn cursor_on_inaccessible_desktop(target: &str, message: &str) -> bool {
    target.is_empty() && message.starts_with("unable to get cursor position: ") && message.ends_with("(0x80070005)")
}

#[cfg(windows)]
#[test]
fn cursor_filter_only_matches_access_denied_from_gpui() {
    let message = "unable to get cursor position: Access is denied. (0x80070005)";
    assert!(cursor_on_inaccessible_desktop("", message));
    assert!(!cursor_on_inaccessible_desktop("other", message));
    assert!(!cursor_on_inaccessible_desktop("", "unable to get cursor position: (0x80070006)"));
    assert!(!cursor_on_inaccessible_desktop("", "unable to draw: Access is denied. (0x80070005)"));
}

impl log_facade::Log for ToLunaLog {
    fn enabled(&self, metadata: &log_facade::Metadata) -> bool {
        bridged(metadata.level(), metadata.target())
    }

    fn log(&self, record: &log_facade::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        if is_teardown_noise(&message) {
            return;
        }
        #[cfg(windows)]
        if record.level() == log_facade::Level::Error && cursor_on_inaccessible_desktop(record.target(), &message) {
            return;
        }
        let message = match record.target() {
            "" => message,
            target => format!("{target}: {message}"),
        };
        match record.level() {
            log_facade::Level::Error => crate::log::error("window", &message),
            log_facade::Level::Warn => crate::log::warn("window", &message),
            _ => crate::log::info("window", &message),
        }
    }

    fn flush(&self) {}
}

/// Runs the window until its app quits (the tray's Quit, an update): the
/// window, then, once it is open, what runs beside it (`start`). Closing the
/// window hides it to the tray. The core runs on after it. Err with why when
/// the window could not open (no usable GPU device, shaders that do not
/// compile): nothing was started then (lib.rs `run`). On macOS that never
/// comes back: gpui ends the process.
pub(crate) fn run() -> Result<(), String> {
    crate::log::start_queue();
    crate::diagnostics::start(true);
    if log_facade::set_boxed_logger(Box::new(ToLunaLog)).is_ok() {
        log_facade::set_max_level(log_facade::LevelFilter::Info);
    }
    let (mailbox, inbox) = luna_window::mailbox();
    // The build stamp as well as the version: test builds between two
    // releases share a version, and only the commit tells them apart.
    crate::log::start(&format!(
        "starting luna {} build {} core {} (native window)",
        env!("CARGO_PKG_VERSION"),
        env!("LUNA_BUILD"),
        env!("LUNA_CORE_FP")
    ));
    // What the crash screen says of the run before, read before this one's
    // record replaces it.
    crate::lifecycle::find_previous();
    let title = crate::desktop::product_name();
    let services = mailbox.clone();
    let watch = std::rc::Rc::new(std::cell::RefCell::new(None));
    let running_watch = watch.clone();
    let options = luna_window::Options {
        title: title.into(),
        theme: theme(),
        background: crate::background(),
        #[cfg(luna_test)]
        drive_file: std::env::var_os(TEST_DRIVE).map(PathBuf::from),
        on_open: Box::new(move || {
            OPENED.store(true, Ordering::Release);
            *running_watch.borrow_mut() = Some(crate::diagnostics::watch_window(services.clone()));
            start(services)
        }),
        on_quit: Box::new(move || {
            QUITTING.store(true, Ordering::Release);
            // The tray's Quit or Restart window this quit is for, if one:
            // the window wrote its chat list (or the person chose to quit
            // without it), so it goes ahead now. The session's end noted its
            // own reason first (sysmenu.rs).
            let way = desktop::take_way();
            if way.is_none() {
                crate::lifecycle::exiting("the window's app quit; the core and its sessions stay");
            }
            desktop::stop();
            let guests = environments::close_guests();
            // A quit from the window or the tray waited for the chat list
            // (`flush_window_state`), or the person chose to quit without
            // it; the session's end drained every writer in its hook. Either
            // way the list is tried once more (the window's own flush just
            // now may have handed over a last change), and the log is where
            // a failure can still be said. At the session's end it has what
            // that end has left of its time.
            if crate::sysmenu::session_ending() {
                if let Err(why) = environments::flush_workspaces(crate::lifecycle::left(crate::lifecycle::deadline())) {
                    crate::log::error("window", &format!("the chat list's last change was not saved: {why}"));
                }
            } else {
                let _ = drain_writers(CHATS_DRAIN, OTHERS_DRAIN);
            }
            // A Claude Code model ask may still be saving a renewed token;
            // its cleanup runs only while Luna does. Not as the Windows
            // session ends as a whole, which ends the ask with everything
            // else (sysmenu.rs).
            if !crate::sysmenu::session_ending_whole() {
                crate::claude::models::wait_for_asks();
            }
            // Only now, the list written: the core shut down (Quit), the
            // new window started (Restart window).
            if let Some((way, leaving)) = way {
                desktop::finish(way, leaving, guests);
            }
            crate::emit::stop();
            crate::power::clear();
            watch.borrow_mut().take();
            // On macOS gpui ends the process from here.
            crate::log::flush();
        }),
    };
    // `mailbox` lives as long as the window: dropping the last one would end
    // the window's inbox.
    let ran = luna_window::run(Arc::new(NativeHost::default()), inbox, options);
    drop(mailbox);
    ran
}

/// The window has opened (`Options::on_open` ran): a panic from here on is
/// no failure to open (lib.rs `run`).
static OPENED: AtomicBool = AtomicBool::new(false);

pub(crate) fn opened() -> bool {
    OPENED.load(Ordering::Acquire)
}

/// The test build's driver: a file of lines a smoke script has the window
/// act on (luna_window's drive.rs), as no global input may. Compiled into the
/// test build alone.
#[cfg(luna_test)]
const TEST_DRIVE: &str = "LUNA_TEST_DRIVE";

/// What runs beside the open window, from its thread.
fn start(mailbox: Mailbox) {
    // Events reach the window through its inbox, a session's output its
    // sink; installed before anything that could send one starts.
    let events = mailbox.clone();
    environments::set_mailbox(mailbox.clone());
    crate::emit::install_for(luna_window::event::wants, move |event, payload| {
        // OPEN_CHAT is admitted only by a display-time toast token.
        if event != luna_window::desktop::event::OPEN_CHAT {
            events.event(event, payload);
        }
    });
    // The tray, a notification's click, a second launch's hand-over and the
    // session's end; the single instance was claimed before the window opened.
    desktop::start(mailbox.clone());
    // The previous run's end is reported before the heartbeat starts; it
    // pings the window's thread through its inbox.
    crate::lifecycle::start(Box::new(move |f| mailbox.run_on_ui(f)));
    crate::applied::drop_0_19_ledger();
    // The setups earlier updates staged have run by now; off this thread.
    crate::desktop::updater::clear_downloads_in_background(crate::paths::data_dir());
    // The sessions, the hooks' listener, the agents and power all run in the
    // core (coreproc.rs); the window finds or starts it.
    crate::corelink::start();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_delayed_save_from_this_pc_cannot_acknowledge_its_next_attachment() {
        let written = Arc::new(Written::new());
        let (release, delayed) = std::sync::mpsc::channel();
        let delayed = Mutex::new(delayed);
        let saves = written.clone();
        let pc = Writer::new_told(
            "fixture",
            move |save: &Save| {
                if save.generation == 2 {
                    delayed.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
                }
                saves.record(save);
                Ok(())
            },
            None,
        );
        let save = |generation, seq| Save { seq, text: String::new(), generation };
        pc.put(save(0, 40));
        pc.flush(Duration::from_secs(10)).unwrap();
        let guest = Written::new();
        guest.record(&save(1, 7));
        pc.put(save(2, 1));
        assert_eq!(written.for_attachment(2), 0);
        assert_eq!(guest.for_attachment(1), 7);
        release.send(()).unwrap();
        pc.flush(Duration::from_secs(10)).unwrap();
        assert_eq!(written.for_attachment(2), 1);
        assert_eq!(written.for_attachment(0), 0);
    }

    #[test]
    fn generic_dispatch_refuses_the_coordinator_even_on_this_pc() {
        for cmd in ["coordinate_environment", "quit_all"] {
            assert!(corecmd::lane(cmd).is_none());
            assert!(dispatch(cmd, json!({"op":"List"})).unwrap_err().contains("no command"));
        }
    }

    #[test]
    fn guest_paths_never_reach_local_openers() {
        let guest = target::Guest {
            id: "guest".into(),
            generation: 1,
            binding: Arc::new(|| Binding { revision: Some(1), ..Default::default() }),
            request: Arc::new(|_, _, _, _| panic!("the desktop action reached the guest relay")),
            send: Arc::new(|_, _, _| panic!("the desktop action reached the guest relay")),
            outputs: Arc::new(Outputs::default()),
        };
        for command in [
            "coordinate_environment",
            "account_selectors",
            "move_account_selectors",
            "set_agent_account",
            "library_set_accounts",
            "library_set_audience",
            "library_set_runs_on",
            "library_overview",
            "library_write_checked",
            "read_text_file",
            "open_text_file_editor",
            "open_text_file_folder",
            "open_session_folder",
            "open_pane_folder",
            "pane_repository",
            "library_open",
            "update_install",
            "arm_power_off",
            "set_keep_awake",
            "window_state",
        ] {
            assert!(guest
                .call(&Binding::default(), command, json!({"path": r"C:\Windows\notepad.exe"}), |_, _| panic!(
                    "the guest reached the desktop"
                ))
                .is_err());
        }
        assert!(guest.send(&Binding::default(), "tray_awake", Value::Null, |_| panic!("guest reached the tray")).is_err());
        let host = Arc::new(NativeHost { guest: Some(guest) });
        assert!(futures::executor::block_on(host.call("environment_create", json!({"name":"work"}))).is_err());
        assert!(futures::executor::block_on(host.read_text_file("/etc/passwd".into())).is_err());
    }

    #[test]
    fn a_stale_sync_offer_cannot_change_the_host_from_a_guest() {
        let guest = target::Guest {
            id: "guest".into(),
            generation: 2,
            binding: Arc::new(|| Binding { revision: Some(1), ..Default::default() }),
            request: Arc::new(|_, _, _, _| panic!("the stale offer reached the relay")),
            send: Arc::new(|_, _, _| panic!("the stale offer reached the relay")),
            outputs: Arc::new(Outputs::default()),
        };
        assert_eq!(
            guest.call(&Binding::default(), "gsync_turn_off", json!({"profile":"Luna"}), |_, _| panic!("guest reached the host")),
            Err("This action is only available on This PC".into())
        );
    }

    #[test]
    fn only_the_teardown_resize_and_move_errors_go_unlogged_once_quitting() {
        let resize = "handling resize for window WindowId(1v1): app was released";
        let moved = "handling move for window WindowId(1v1): app was released";
        let other = "handling resize for window WindowId(1v1): window not found";
        QUITTING.store(false, Ordering::Release);
        assert!(!is_teardown_noise(resize), "before a quit it is an error worth the log");
        QUITTING.store(true, Ordering::Release);
        assert!(is_teardown_noise(resize) && is_teardown_noise(moved));
        assert!(!is_teardown_noise(other) && !is_teardown_noise("app was released"));
        QUITTING.store(false, Ordering::Release);
    }

    #[test]
    fn guest_files_are_read_only_over_the_bound_relay_and_not_for_ever() {
        let binding = Binding { revision: Some(5), ..Default::default() };
        let expected = binding.clone();
        let guest = target::Guest {
            id: "guest".into(),
            generation: 1,
            binding: Arc::new(|| Binding { revision: Some(5), ..Default::default() }),
            request: Arc::new(move |origin, command, args, within| {
                assert_eq!(origin, &expected);
                assert_eq!(args, json!({"path":"/home/agent/projects/site/README.md"}));
                assert!(within.is_some_and(|wait| wait <= Duration::from_secs(15)), "{command} waits for good");
                Err(format!("{command} did not answer"))
            }),
            send: Arc::new(|_, _, _| panic!("a file is asked for on the call lane")),
            outputs: Arc::new(Outputs::default()),
        };
        for cmd in [luna_window::cmd::READ_GUEST_TEXT_FILE, luna_window::cmd::GUEST_TEXT_FILE_MODIFIED] {
            let answer = guest.call(&binding, cmd, json!({"path":"/home/agent/projects/site/README.md"}), |_, _| {
                panic!("a guest's file was looked for on This PC")
            });
            assert_eq!(answer, Err(format!("{cmd} did not answer")), "its failure is the answer");
        }
    }

    #[test]
    fn the_viewer_of_an_environment_reads_and_checks_over_its_own_link() {
        let path = "/home/agent/projects/site/README.md";
        // An address without a workspace belongs to This PC's window, whose
        // attachment counts as current here.
        let binding = || Binding { revision: Some(5), incarnation: Some("a".repeat(32)), ..Default::default() };
        let answers = Arc::new(Mutex::new(Vec::<Result<Value, String>>::new()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (from, to) = (answers.clone(), asked.clone());
        let guest = target::Guest {
            id: "guest".into(),
            generation: 0,
            binding: Arc::new(binding),
            request: Arc::new(move |origin, command, args, _| {
                assert_eq!((origin, args), (&binding(), json!({ "path": path })));
                to.lock().unwrap().push(command);
                from.lock().unwrap().remove(0)
            }),
            send: Arc::new(|_, _, _| panic!("a file is asked for on the call lane")),
            outputs: Arc::new(Outputs::default()),
        };
        let host = Arc::new(NativeHost { guest: Some(guest) });
        let read = |answer| {
            answers.lock().unwrap().push(answer);
            futures::executor::block_on(host.clone().read_text_file(path.into()))
        };
        let file = read(Ok(json!({"text":"# Site"}))).unwrap();
        assert_eq!(file.contents["text"], "# Site");
        answers.lock().unwrap().push(Ok(json!("2026-01-02T03:04:05Z")));
        assert_eq!(futures::executor::block_on(file.modified.unwrap()()), Ok(json!("2026-01-02T03:04:05Z")));
        assert_eq!(*asked.lock().unwrap(), [luna_window::cmd::READ_GUEST_TEXT_FILE, luna_window::cmd::GUEST_TEXT_FILE_MODIFIED]);

        // The link's own refusals are said in words, the environment's as they are.
        for (error, said) in [
            (format!("{} 15000 ms", crate::corelink::NO_ANSWER), "The environment did not answer in time."),
            (
                format!("{} read_guest_text_file from the environment core", crate::corelink::INVALID_REPLY),
                "The environment's answer is not one Luna can show.",
            ),
            (GUEST_NOT_CONNECTED.into(), "The environment is not connected."),
            ("not a text file".into(), "not a text file"),
        ] {
            assert_eq!(read(Err(error)).err().as_deref(), Some(said));
        }
    }

    #[test]
    fn guest_library_folder_commands_use_only_the_bound_relay() {
        let binding = Binding { revision: Some(5), ..Default::default() };
        let expected = binding.clone();
        let guest = target::Guest {
            id: "guest".into(),
            generation: 1,
            binding: Arc::new(|| Binding { revision: Some(5), ..Default::default() }),
            request: Arc::new(move |origin, command, _, _| {
                assert_eq!(origin, &expected);
                Ok(json!(command))
            }),
            send: Arc::new(|_, _, _| panic!("folder placement uses the call lane")),
            outputs: Arc::new(Outputs::default()),
        };
        for cmd in [
            "library_folder_overview",
            "library_move_folder_rules",
            "library_set_folder",
            "library_set_folder_skill",
            "library_widen_folder",
        ] {
            assert_eq!(
                guest.call(&binding, cmd, json!({"path":"/home/agent/projects/site"}), |_, _| panic!("folder placement reached desktop")),
                Ok(json!(cmd)),
            );
        }
        for cmd in [
            "library_set_accounts",
            "library_choose_instructions",
            "library_set_instructions",
            "library_set_audience",
            "library_set_runs_on",
            "library_hooks",
            "library_hook_approve",
            "library_hook_accounts",
            "library_hook_script",
            "library_sync",
            "library_set_source",
        ] {
            assert!(target::guard(cmd).is_err(), "{cmd}");
        }
    }

    /// Every command the window calls has an answer here, every one it
    /// sends a taker, and none of the window's own shadows one of the core's.
    #[test]
    fn every_command_the_window_names_is_dispatched() {
        for cmd in luna_window::cmd::ALL
            .iter()
            .chain(luna_window::desktop::cmd::CALLED)
            .chain(luna_window::status::cmd::CALLED)
            .chain(luna_window::panels::cmd::CALLED)
            .chain(luna_window::dialogs::cmd::CALLED)
        {
            let own = OWN.iter().chain(panels::OWN).chain(dialogs::OWN).any(|(c, _)| c == cmd);
            assert!(own || environments::handles(cmd) || corecmd::lane(cmd) == Some(Lane::Call), "{cmd} has no answer in native.rs");
            let guest_call = if corecmd::lane(cmd) == Some(Lane::Call) && target::guard(cmd).is_ok() {
                Some(*cmd)
            } else if *cmd == "write_account_config_checked" {
                Some("save_account_config")
            } else {
                None
            };
            if let Some(guest_call) = guest_call {
                assert!(luna_window::guest_wire::has_reply_shape(guest_call), "{guest_call} has no guest reply shape");
            }
        }
        for cmd in luna_window::cmd::SENT.iter().chain(luna_window::desktop::cmd::SENT).chain(luna_window::panels::cmd::SENT) {
            let own = OWN_SENT.iter().chain(panels::OWN_SENT).any(|(c, _)| c == cmd);
            assert!(own || corecmd::lane(cmd) == Some(Lane::Send), "{cmd} has no taker in native.rs");
        }
        for (cmd, _) in OWN.iter().chain(OWN_SENT).chain(panels::OWN).chain(panels::OWN_SENT).chain(dialogs::OWN) {
            assert!(corecmd::lane(cmd).is_none(), "{cmd} is the core's");
        }
        // One name, one answer.
        let mut names: Vec<&str> =
            OWN.iter().chain(OWN_SENT).chain(panels::OWN).chain(panels::OWN_SENT).chain(dialogs::OWN).map(|(c, _)| *c).collect();
        for (cmd, _) in environments::COMMANDS.iter().chain(environments::ROW_COMMANDS) {
            assert!(corecmd::lane(cmd).is_none(), "{cmd} is the core's");
            names.push(cmd);
        }
        names.sort_unstable();
        assert!(names.windows(2).all(|w| w[0] != w[1]), "a name twice: {names:?}");
        assert!(dispatch("nope", Value::Null).unwrap_err().contains("no command"));
        assert!(dispatch("write_session", json!({})).unwrap_err().contains("sent, not called"));
    }

    /// Every event the window listens to is one Luna sends.
    #[test]
    fn every_event_the_window_hears_is_sent() {
        let senders = [
            include_str!("corelink.rs"),
            include_str!("coreproc.rs"),
            include_str!("pty/spawn.rs"),
            include_str!("pty/mod.rs"),
            include_str!("power/machine.rs"),
            include_str!("background/rows.rs"),
            include_str!("environments/monitor.rs"),
            include_str!("library/exchange/host.rs"),
            include_str!("library/exchange/guest.rs"),
            include_str!("library/hooks/places.rs"),
            include_str!("agents/operator.rs"),
            include_str!("settings/unread.rs"),
            include_str!("mcp/settings/set.rs"),
        ];
        for event in luna_window::event::ALL.iter().filter(|e| **e != luna_window::event::STATE_SAVED) {
            assert!(
                event == &luna_window::event::CORE_STATE || senders.iter().any(|s| s.contains(&format!("\"{event}\""))),
                "{event} is sent nowhere"
            );
        }
        // The window's own, from here.
        assert!(include_str!("native/environments.rs").contains("event::STATE_SAVED,"));
        // The desktop's, by their names in the window crate.
        let desktop = include_str!("native/desktop.rs");
        for (name, event) in [
            ("UPDATE_PROGRESS", luna_window::desktop::event::UPDATE_PROGRESS),
            ("GPU_HINT", luna_window::desktop::event::GPU_HINT),
            ("GSYNC_OFFER", luna_window::desktop::event::GSYNC_OFFER),
        ] {
            assert!(desktop.contains(&format!("emit::to_ui(event::{name},")), "{event} is sent nowhere");
        }
        assert!(include_str!("native/environments.rs").contains("click.open_chat(inbox,"));
        assert_eq!(luna_window::desktop::event::ALL.len(), 4);
        // The status bar's: the core's power state reaches it through the
        // core's events, the CLI status from this process.
        assert_eq!(luna_window::status::event::ALL, [luna_window::status::event::POWER_STATE, luna_window::status::event::CLI_STATUS]);
        assert!(include_str!("power/mod.rs").contains(&format!("\"{}\"", luna_window::status::event::POWER_STATE)));
        assert!(include_str!("cli.rs").contains(&format!("\"{}\"", luna_window::status::event::CLI_STATUS)));
        // The panels', where they are sent.
        for event in luna_window::panels::event::ALL {
            assert!(
                [include_str!("cli.rs"), include_str!("account_blocks.rs")].iter().any(|s| s.contains(&format!("\"{event}\""))),
                "{event} is sent nowhere"
            );
        }
        let output = luna_window::event::PTY_OUTPUT;
        assert!(include_str!("pty/spawn.rs").contains(&format!("\"{output}\"")), "{output} is sent nowhere");
    }

    struct Pane(Mutex<Vec<u8>>, bool, Mutex<Vec<Option<u64>>>);

    impl OutputSink for Pane {
        fn bytes(&self, data: &[u8], offset: Option<u64>) -> bool {
            self.0.lock().unwrap().extend_from_slice(data);
            self.2.lock().unwrap().push(offset);
            self.1
        }
    }

    #[test]
    fn native_output_overflow_drops_only_the_piece_and_keeps_the_route() {
        let (mailbox, _inbox) = luna_window::mailbox();
        let old = Outputs::new(&mailbox, Target::ThisPc);
        let held = old.budget.reserve(luna_window::OutputBudget::BYTES).unwrap();
        drop(old);
        let native = Outputs::new(&mailbox, Target::ThisPc);
        let guest = Outputs::new(&mailbox, Target::Docker(crate::environments::EnvironmentId::try_from("b".repeat(32)).unwrap()));
        let pane = || Arc::new(Pane(Mutex::default(), true, Mutex::default()));
        let (local, other) = (pane(), pane());
        native.route("same", local.clone());
        guest.route("same", other.clone());
        let output = json!({"id":"same","data":"x"});
        native.feed(&output);
        assert!(local.0.lock().unwrap().is_empty());
        guest.feed_at(&output, &Binding { target: guest.target.clone(), ..Default::default() });
        assert_eq!(*other.0.lock().unwrap(), b"x");
        drop(held);
        native.feed(&output);
        assert_eq!(*local.0.lock().unwrap(), b"x");
    }

    /// Only the events the window takes reach its side of `emit`; a
    /// session's output goes to the sink routed for it, and to nothing else,
    /// and is not even taken while none is.
    #[test]
    fn a_sessions_output_goes_to_its_sink_and_nothing_else_comes_in_but_what_the_window_takes() {
        assert!(luna_window::event::wants(luna_window::event::CORE_STATE));
        assert!(!luna_window::event::wants("agents://changed"));
        assert!(!luna_window::event::wants(luna_window::event::PTY_OUTPUT), "PTY output bypasses the inbox");
        let outputs = Outputs::default();
        let (a, b) = (Arc::new(Pane(Mutex::default(), true, Mutex::default())), Arc::new(Pane(Mutex::default(), false, Mutex::default())));
        outputs.route("a", a.clone());
        let other =
            Binding { target: Target::Docker(crate::environments::EnvironmentId::try_from("b".repeat(32)).unwrap()), ..Default::default() };
        outputs.feed_at(&json!({"id":"a","data":"wrong target"}), &other);
        assert!(a.0.lock().unwrap().is_empty());
        outputs.route("b", b.clone());
        assert!(outputs.any());
        outputs.feed(&json!({ "id": "a", "data": "hello ", "offset": 0 }));
        outputs.feed(&json!({ "id": "c", "data": "nobody's" }));
        outputs.feed(&json!({ "id": "a", "data": "world" }));
        outputs.feed(&json!({ "id": "a" }));
        assert_eq!(*a.0.lock().unwrap(), b"hello world");
        assert_eq!(*a.2.lock().unwrap(), [Some(0), None], "the offset, where the core sent one");
        // A sink that says it is gone is let go of after its last chunk.
        outputs.feed(&json!({ "id": "b", "data": "x" }));
        outputs.feed(&json!({ "id": "b", "data": "y" }));
        assert_eq!(*b.0.lock().unwrap(), b"x");
        outputs.unroute("a", &sink_of(&a));
        outputs.feed(&json!({ "id": "a", "data": "!" }));
        assert_eq!(*a.0.lock().unwrap(), b"hello world");
        assert!(!outputs.any());
    }

    fn sink_of(pane: &Arc<Pane>) -> Arc<dyn OutputSink> {
        pane.clone()
    }

    /// A pane that goes lets go of its own route, without waiting for output,
    /// and never of the one a later pane of its session took.
    #[test]
    fn an_old_pane_cannot_take_its_replacements_route() {
        let outputs = Outputs::default();
        let (old, new) =
            (Arc::new(Pane(Mutex::default(), true, Mutex::default())), Arc::new(Pane(Mutex::default(), true, Mutex::default())));
        outputs.route("a", old.clone());
        outputs.route("a", new.clone());
        outputs.unroute("a", &sink_of(&old));
        outputs.feed(&json!({ "id": "a", "data": "x" }));
        assert_eq!(*new.0.lock().unwrap(), b"x");
        outputs.unroute("a", &sink_of(&new));
        assert!(!outputs.any());
    }

    /// Theme choices made faster than they are written: the last one is the
    /// one kept, an earlier one is never written after it, and `flush` waits
    /// for it.
    #[test]
    fn the_theme_writer_keeps_the_latest_choice_and_flushes_it() {
        static WRITTEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        fn slow(v: &u32) -> Result<(), String> {
            std::thread::sleep(Duration::from_millis(30));
            WRITTEN.lock().unwrap().push(*v);
            if *v == 3 {
                Err("disk full".into())
            } else {
                Ok(())
            }
        }
        let writer = Writer::new("test", slow);
        for v in 1..=20 {
            writer.put(v);
        }
        assert!(writer.flush(Duration::from_secs(10)).is_ok());
        let written = WRITTEN.lock().unwrap().clone();
        assert_eq!(written.last(), Some(&20));
        assert!(written.windows(2).all(|w| w[0] < w[1]), "in order: {written:?}");
        assert!(written.len() < 20, "superseded choices are skipped: {written:?}");
        // A failure is logged and does not stop the next.
        writer.put(3);
        writer.put(21);
        assert!(writer.flush(Duration::from_secs(10)).is_ok());
        assert_eq!(WRITTEN.lock().unwrap().last(), Some(&21));
        // Nothing waiting: flushed at once.
        assert!(writer.flush(Duration::ZERO).is_ok());
    }

    /// A write that fails is not done: it is tried again until it is
    /// written, each attempt told, and `flush` tries it at once and says why
    /// while it is not.
    #[test]
    fn a_failed_write_is_tried_again_and_not_counted_as_done() {
        static FAILS_LEFT: Mutex<u32> = Mutex::new(2);
        static TOLD: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());
        fn flaky(_: &u32) -> Result<(), String> {
            let mut left = FAILS_LEFT.lock().unwrap();
            if *left > 0 {
                *left -= 1;
                return Err("sharing violation".into());
            }
            Ok(())
        }
        fn told(v: &u32, wrote: &Result<(), String>) {
            TOLD.lock().unwrap().push((*v, wrote.is_ok()));
        }
        let writer = Writer::new_told("test", flaky, Some(told));
        writer.put(7);
        assert_eq!(writer.flush(Duration::from_secs(10)), Err("sharing violation".into()), "not done while it fails");
        // Each flush an attempt now, well inside the writer's own wait.
        let started = std::time::Instant::now();
        let mut flushes = 1;
        while writer.flush(Duration::from_secs(10)).is_err() {
            flushes += 1;
            assert!(flushes < 5, "written on a later try");
        }
        assert!(started.elapsed() < RETRY_FIRST + RETRY_FIRST * 2, "the waits were cut short");
        assert_eq!(*TOLD.lock().unwrap(), [(7, false), (7, false), (7, true)]);
    }

    /// The wait after a failure is the writer's: a value put meanwhile is
    /// not tried before it is over, so a burst of changes on a failing disk
    /// is no burst of writes; `flush` cuts it short.
    #[test]
    fn a_new_value_waits_out_the_writers_wait() {
        static TRIED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        fn failing(v: &u32) -> Result<(), String> {
            TRIED.lock().unwrap().push(*v);
            Err("denied".into())
        }
        let writer = Writer::new("test", failing);
        writer.put(1);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while TRIED.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        for v in 2..=10 {
            writer.put(v);
        }
        std::thread::sleep(RETRY_FIRST / 2);
        assert_eq!(*TRIED.lock().unwrap(), [1], "nothing tried inside the wait");
        let started = std::time::Instant::now();
        assert_eq!(writer.flush(Duration::from_secs(5)), Err("denied".into()));
        assert!(started.elapsed() < RETRY_FIRST, "flush tried it at once");
        assert_eq!(*TRIED.lock().unwrap(), [1, 10], "the latest, once");
    }

    /// A writer let go ends its thread, one whose writes keep failing too:
    /// that one has its value to try again and never waits for the next.
    #[test]
    fn a_retired_writer_lets_its_thread_go() {
        for fails in [false, true] {
            let writer = Writer::new("test", move |_: &u32| if fails { Err("denied".into()) } else { Ok(()) });
            writer.put(1);
            assert_eq!(writer.flush(Duration::from_secs(5)).is_err(), fails);
            writer.retire();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while Arc::strong_count(&writer) > 1 {
                assert!(std::time::Instant::now() < deadline, "its thread still holds it (fails: {fails})");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// The core's state as the core link holds it, read back as the window
    /// reads it: every state, with a core and without.
    #[test]
    fn the_core_state_reaches_the_window_as_it_was() {
        use luna_window::dto::{CoreState, LinkState as Seen};
        let core = crate::ipc::Welcome {
            incarnation: None,
            pid: 7,
            version: "0.20.0".into(),
            build: "abc1234".into(),
            fingerprint: "0011223344556677".into(),
            started: 1_763_500_000_000,
            sessions: 3,
            left_only: 0,
            stopped_for_update: false,
            refused: Some("elevated".into()),
            guest: None,
            codex_sandbox_available: Some(false),
            maintenance: 0,
            environment_work: false,
        };
        for (state, seen) in [
            ("starting", Seen::Starting),
            ("up", Seen::Up),
            ("down", Seen::Down),
            ("mismatch", Seen::Mismatch),
            ("elevated", Seen::Elevated),
        ] {
            for (core, error) in [(None, None), (Some(core.clone()), Some("why".to_string()))] {
                let sent =
                    crate::corelink::LinkState { state, core: core.clone(), error: error.clone(), revision: 9, ..Default::default() };
                let got: CoreState = serde_json::from_value(serde_json::to_value(&sent).unwrap()).unwrap();
                assert_eq!(got.state, seen);
                assert_eq!(got.error, error);
                assert_eq!(got.revision, 9);
                let Some(core) = core else {
                    assert!(got.core.is_none());
                    continue;
                };
                let got = got.core.unwrap();
                assert_eq!(got.codex_sandbox_available, core.codex_sandbox_available);
                assert_eq!(
                    (got.pid, got.version, got.build, got.fingerprint, got.started, got.sessions, got.refused),
                    (core.pid, core.version, core.build, core.fingerprint, core.started, core.sessions, core.refused)
                );
            }
        }
        // A core that does not say `refused` (one older than the check) reads
        // as none.
        let older = json!({ "state": "up", "core": { "pid": 1, "version": "0.11.0", "build": "x", "fingerprint": "y", "started": 0 }, "error": null });
        assert_eq!(serde_json::from_value::<CoreState>(older).unwrap().core.unwrap().refused, None);
    }

    /// The theme's settings file takes what the window sends and gives back
    /// the system's for anything it cannot read.
    #[test]
    fn the_theme_is_read_as_the_window_names_it() {
        for (text, pref) in [("\"light\"", ThemePref::Light), ("\"dark\"", ThemePref::Dark), ("\"system\"", ThemePref::System)] {
            let s: WindowSettings = serde_json::from_str(&format!("{{\"theme\":{text}}}")).unwrap();
            assert_eq!(s.theme, pref);
        }
        assert!(serde_json::from_str::<WindowSettings>("{\"theme\":\"sepia\"}").is_err());
        assert_eq!(serde_json::from_str::<WindowSettings>("{}").unwrap().theme, ThemePref::System);
        assert!(set_window_theme(json!({ "theme": "sepia" })).unwrap_err().starts_with("bad arguments"));
    }

    #[test]
    fn window_json_drops_the_retired_title_bar_setting_on_write_and_keeps_other_choices() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("window.json");
        let legacy = br#"{
            "version": 2, "frostedTitleBar": true, "theme": "dark", "sound": false,
            "editor": "", "newChat": { "worktree": false, "tools": true }, "gsyncAsk": false
        }"#;
        crate::secret::write_private(&file, legacy).unwrap();
        let before = read_kept_at(&file).unwrap();
        assert_eq!(before["frostedTitleBar"], true);
        update_settings_at(&file, |_| {}).unwrap();
        let after = read_kept_at(&file).unwrap();
        let mut expected = before;
        expected.remove("frostedTitleBar");
        assert_eq!(after, expected);
        let settings: WindowSettings = serde_json::from_value(Value::Object(after)).unwrap();
        assert_eq!(settings.theme, ThemePref::Dark);
        assert!(!settings.prefs.sound);
        assert_eq!(settings.prefs.editor, "");
        assert!(!settings.prefs.new_chat.worktree);
        assert!(settings.prefs.new_chat.tools);
        assert!(!settings.prefs.gsync_ask);
    }

    /// A write keeps what it does not change, says this build wrote it, and
    /// writes nothing over a file that is there and cannot be read.
    #[test]
    fn window_json_is_changed_by_key_and_never_written_over_unread() {
        let dir = std::env::temp_dir().join(format!("luna-window-json-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("window.json");
        update_settings_at(&file, |k| {
            k.insert("theme".into(), json!("dark"));
        })
        .unwrap();
        update_settings_at(&file, |k| {
            k.insert("sound".into(), json!(false));
        })
        .unwrap();
        let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(kept, json!({ "theme": "dark", "sound": false, "version": SETTINGS_VERSION }));
        // A folder in its place cannot be read as a file: refused, left as it is.
        let unread = dir.join("unread.json");
        std::fs::create_dir(&unread).unwrap();
        let e = update_settings_at(&unread, |k| {
            k.insert("theme".into(), json!("light"));
        })
        .unwrap_err();
        assert!(e.contains("not written over"), "{e}");
        assert!(unread.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
