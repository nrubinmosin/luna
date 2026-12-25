//! The panels' window-owned preferences and private drafts, and the adapters
//! that preserve their account editor DTOs over the selected core's link.

use super::{Command, Writer};
use crate::provider::Provider;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// A command's arguments, as the window sends them.
fn args<T: DeserializeOwned>(args: Value) -> Result<T, String> {
    serde_json::from_value(args).map_err(|e| format!("bad arguments: {e}"))
}

fn answer<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

/// A command over a function of the named arguments, each read as its type
/// and handed over as the function takes it (`Into`). `ok` for a function
/// that cannot fail, `res` for one that answers a `Result`.
macro_rules! own {
    (ok $f:path $(, $arg:ident : $ty:ty)*) => {
        |a| {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            #[allow(dead_code)]
            struct A { $($arg: $ty),* }
            let A { $($arg),* } = args(a)?;
            answer($f($($arg.into()),*))
        }
    };
    (res $f:path $(, $arg:ident : $ty:ty)*) => {
        |a| {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            #[allow(dead_code)]
            struct A { $($arg: $ty),* }
            let A { $($arg),* } = args(a)?;
            answer($f($($arg.into()),*)?)
        }
    };
}

use crate::library as lib;

mod config_draft;

/// Every command of the panels' the window may call, by name.
pub(super) const OWN: &[(&str, Command)] = &[
    ("library_draft", |_| answer(drafts_for(None).kept_draft())),
    ("library_open", own!(res lib::library_open, skill: Option<String>)),
    ("window_prefs", |_| answer(read_prefs())),
    ("import_window_prefs", import_window_prefs),
    ("app_version", |_| answer(env!("CARGO_PKG_VERSION"))),
    ("account_config_draft", |a| drafts_for(None).account.get(a)),
    ("review_account_config_draft", |_| drafts_for(None).account.review()),
    ("discard_account_config_draft", |a| drafts_for(None).discard_config(a)),
    ("write_account_config_checked", |a| save_account_config_with(a, |args| crate::corelink::request("save_account_config".into(), args))),
];

/// Every command of the panels' the window may send, by name.
pub(super) const OWN_SENT: &[(&str, Command)] = &[
    ("set_window_prefs", set_window_prefs),
    ("set_library_draft", |a| drafts_for(None).set_library_draft(a)),
    ("set_account_config_draft", |a| drafts_for(None).account.set(a)),
];

pub(super) fn adapt_core_call(
    drafts: &Drafts,
    cmd: &str,
    args: Value,
    call: impl FnOnce(Value) -> Result<Value, String>,
) -> Result<Value, String> {
    if matches!(cmd, "set_accounts_root" | "rename_account" | "delete_account_checked") {
        let reply = call(args.clone())?;
        return drafts.account_draft_after(cmd, args, reply);
    }
    account_editor_call(cmd, args, call)
}

/// Keep the editor's page DTOs unchanged while bounding the core frame
/// regardless of how much JSON would escape a settings file's text.
fn account_editor_call(cmd: &str, mut args: Value, call: impl FnOnce(Value) -> Result<Value, String>) -> Result<Value, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if matches!(cmd, "check_account_config" | "format_account_config") {
        let text = args["text"].as_str().ok_or("bad arguments: missing settings text")?;
        if text.len() as u64 > crate::boundary::SETTINGS_MAX {
            return Err("The settings file is larger than 4 MiB".into());
        }
        args["text"] = STANDARD.encode(text).into();
    }
    let mut reply = call(args)?;
    let text = match cmd {
        "read_account_config" => reply.get_mut("text").ok_or("missing settings text")?,
        "format_account_config" => &mut reply,
        _ => return Ok(reply),
    };
    let encoded = text.as_str().ok_or("missing settings text")?;
    if encoded.len() > (crate::boundary::SETTINGS_MAX as usize).div_ceil(3) * 4 {
        return Err("The settings file is larger than 4 MiB".into());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| "Invalid settings payload")?;
    if bytes.len() as u64 > crate::boundary::SETTINGS_MAX {
        return Err("The settings file is larger than 4 MiB".into());
    }
    *text = String::from_utf8(bytes).map_err(|_| "Settings payload is not UTF-8")?.into();
    Ok(reply)
}

pub(super) fn save_account_config_with(a: Value, call: impl FnOnce(Value) -> Result<Value, String>) -> Result<Value, String> {
    use base64::Engine;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct A {
        provider: Provider,
        name: String,
        account_id: String,
        text: String,
        revision: Option<String>,
        force: bool,
    }
    let A { provider, name, account_id, text, revision, force } = args(a)?;
    if text.len() as u64 > crate::boundary::SETTINGS_MAX {
        return Err("The settings file is larger than 4 MiB".into());
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
    call(serde_json::json!({
        "provider": provider, "name": name, "accountId": account_id, "encoded": encoded,
        "revision": revision, "force": force
    }))
}

/// What the native window keeps of its own beside its theme, in
/// `<data>/window.json`: what the page keeps in its local storage.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct WindowPrefs {
    /// Desktop notifications play the system's sound.
    pub sound: bool,
    pub editor: String,
    /// How the new-chat dialog's boxes start in a folder with no start of
    /// its own.
    pub new_chat: NewChatStart,
    /// The window asks whether to turn G-SYNC off in the NVIDIA profile
    /// that holds Luna's exe name (luna_window's `Prefs::gsync_ask`).
    pub gsync_ask: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct NewChatStart {
    /// In a worktree of its own (offered only in a folder in git).
    pub worktree: bool,
    /// With Luna's tools: off unless asked, a session with them pays for
    /// them in context.
    pub tools: bool,
}

/// The window's own (`luna_window`'s `Prefs`), which its pages name as what
/// Luna starts with.
impl Default for WindowPrefs {
    fn default() -> Self {
        let luna_window::panels::Prefs { sound, editor, new_chat: _, gsync_ask } = Default::default();
        WindowPrefs { sound, editor, new_chat: NewChatStart::default(), gsync_ask }
    }
}

impl Default for NewChatStart {
    fn default() -> Self {
        let luna_window::panels::NewChatStart { worktree, tools } = Default::default();
        NewChatStart { worktree, tools }
    }
}

pub(crate) fn read_prefs() -> WindowPrefs {
    super::read_settings().prefs
}

/// `{ prefs }`, sent on the window's thread: handed to the one writer, so a
/// later change is never overwritten by an earlier one.
fn set_window_prefs(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct A {
        prefs: WindowPrefs,
    }
    let A { prefs } = args(a)?;
    prefs_writer().put(prefs);
    Ok(Value::Null)
}

fn write_prefs(prefs: &WindowPrefs) -> Result<(), String> {
    let prefs = serde_json::to_value(prefs).map_err(|e| e.to_string())?;
    super::update_settings(|kept| {
        if let Value::Object(prefs) = prefs {
            kept.extend(prefs);
        }
    })
    .map_err(|e| format!("cannot keep the window's preferences: {e}"))
}

/// `{ sound, newChat: { worktree, tools }, theme }`, each optional: what
/// 0.19's window kept of them (luna_window's import.rs `OldPrefs`), each
/// taken only where `window.json` holds none yet (`read_kept`: in a file
/// 0.20.0 wrote, a key at its default is none). A choice made in this
/// window, or one an import took before, is never written over, so the
/// import goes once. Answered `{ prefs, theme }`: the
/// preferences as they then are, and the theme if it was taken.
fn import_window_prefs(a: Value) -> Result<Value, String> {
    let old: OldPrefs = args(a)?;
    let mut theme = None;
    super::update_settings(|kept| theme = take_old(kept, &old)).map_err(|e| format!("cannot keep the window's preferences: {e}"))?;
    Ok(serde_json::json!({ "prefs": read_prefs(), "theme": theme }))
}

/// What `import_window_prefs` takes.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct OldPrefs {
    sound: Option<bool>,
    new_chat: Option<OldStart>,
    theme: Option<luna_window::ThemePref>,
}

#[derive(Deserialize, Default)]
struct OldStart {
    worktree: Option<bool>,
    tools: Option<bool>,
}

/// `old` into `window.json`'s keys (`kept`), each where none is kept; the
/// theme, where it was taken.
fn take_old(kept: &mut serde_json::Map<String, Value>, old: &OldPrefs) -> Option<luna_window::ThemePref> {
    if let Some(sound) = old.sound {
        kept.entry("sound").or_insert(sound.into());
    }
    if let Some(start) = &old.new_chat {
        // `read_kept` lets a kept `newChat` through only as an object.
        if let Value::Object(kept) = kept.entry("newChat").or_insert_with(|| Value::Object(serde_json::Map::new())) {
            for (key, value) in [("worktree", start.worktree), ("tools", start.tools)] {
                if let Some(value) = value {
                    kept.entry(key).or_insert(value.into());
                }
            }
        }
    }
    let theme = old.theme.filter(|_| !kept.contains_key("theme"))?;
    kept.insert("theme".into(), serde_json::json!(theme));
    Some(theme)
}

pub(super) fn prefs_writer() -> &'static Arc<Writer<WindowPrefs>> {
    static WRITER: OnceLock<Arc<Writer<WindowPrefs>>> = OnceLock::new();
    WRITER.get_or_init(|| Writer::new("prefs", write_prefs))
}

/// How long quitting waits for the last preferences to be written.
pub(super) const PREFS_DRAIN: Duration = Duration::from_secs(2);

/// The library editor's text not saved, as the window last had it: kept in
/// `<data>/library-draft.json` (private) while it differs from the file, so
/// a window that goes with it unsaved (the tray's Quit or Restart window, a
/// crash) offers it at the next open of the library. What the editor read it
/// from goes with it: a restored draft is saved under the same checks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    /// The editor's that keeps it, which a forget names.
    #[serde(default)]
    pub id: String,
    /// As the window names it: `{"skill": name}` and the like.
    pub entry: Value,
    pub root: String,
    #[serde(default)]
    pub root_id: String,
    pub revision: Option<String>,
    pub text: String,
}

/// The data dir's own name for the draft (paths.rs `OWN_NAMES`).
pub(crate) const DRAFT_FILE: &str = "library-draft.json";

/// The most of the draft file read: the editor's largest file
/// (library/system.rs `EDIT_MAX_BYTES`, 1 MiB) as JSON escapes it at worst,
/// and what goes with it.
const DRAFT_MAX: u64 = 8 * 1024 * 1024;

/// The draft file at `path`, read only as a private plain file of Luna's
/// (`secret::read_private`: opened as itself, a link or a file others may
/// open refused) and no further than `DRAFT_MAX`; refused, it is said in the
/// log and none is offered.
fn read_draft(path: &Path) -> Option<Draft> {
    match crate::secret::read_private(path, DRAFT_MAX) {
        Ok(Some(bytes)) => serde_json::from_slice(&bytes)
            .map_err(|e| crate::log::warn("window", &format!("the editor's draft {}: {e}", path.display())))
            .ok(),
        Ok(None) => None,
        Err(e) => {
            crate::log::warn("window", &format!("the editor's draft is not offered: {e}"));
            None
        }
    }
}

/// What is kept after the window sends `draft` (kept, in place of any) or a
/// forget of the draft `forget` names: a draft another editor kept since,
/// under another id, stays. A clear that names no draft leaves what is kept:
/// only a named one is ever cleared.
fn next_draft(kept: Option<Draft>, draft: Option<Draft>, forget: Option<&str>) -> Option<Draft> {
    match (draft, forget) {
        (Some(d), _) => Some(d),
        (None, Some(id)) => kept.filter(|k| k.id != id),
        (None, None) => kept,
    }
}

fn write_draft(path: &Path, draft: &Option<Draft>) -> Result<(), String> {
    match draft {
        Some(d) => {
            let json = serde_json::to_vec(d).map_err(|e| e.to_string())?;
            crate::secret::write_private_synced(path, &json).map_err(|e| format!("cannot keep the editor's draft: {e}"))
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot forget the editor's draft: {e}")),
            _ => Ok(()),
        },
    }
}

pub(super) struct Drafts {
    library_path: PathBuf,
    library_state: Mutex<Option<Option<Draft>>>,
    library_writer: Arc<Writer<Option<Draft>>>,
    account: config_draft::AccountDraft,
}

impl Drafts {
    /// `{ draft }` or `{ draft: null, forget: id }`, sent on the window's
    /// thread: decided here in the order sent, then the latest written by the
    /// one writer, so a draft forgotten after a save is not brought back by an
    /// earlier keystroke's, nor one kept since taken by an older forget.
    fn set_library_draft(&self, a: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct A {
            draft: Option<Draft>,
            #[serde(default)]
            forget: Option<String>,
        }
        let A { draft, forget } = args(a)?;
        if draft.is_none() && forget.is_none() {
            let why = "a clear names no draft (`forget`); nothing was cleared";
            crate::log::warn("window", &format!("the editor's draft: {why}"));
            return Err(why.into());
        }
        let mut state = self.library_state.lock().unwrap_or_else(|e| e.into_inner());
        let kept = state.get_or_insert_with(|| read_draft(&self.library_path));
        let next = next_draft(kept.clone(), draft, forget.as_deref());
        if next != *kept {
            *kept = next.clone();
            self.library_writer.put(next);
        }
        Ok(Value::Null)
    }

    /// The account files were changed on the core. Retire only the draft of
    /// the affected account (or of the old root).
    fn account_draft_after(&self, cmd: &str, args: Value, mut reply: Value) -> Result<Value, String> {
        if cmd == "set_accounts_root" {
            if reply.as_object_mut().and_then(|root| root.remove("changed")) == Some(Value::Bool(true)) {
                self.account.clear();
            }
            return Ok(reply);
        }
        let provider = serde_json::from_value(args["provider"].clone()).map_err(|e| format!("bad provider: {e}"))?;
        if let (Some(path), Some(id)) = (args["path"].as_str(), args["id"].as_str()) {
            self.account.forget_account(provider, path, id);
        }
        Ok(reply)
    }

    fn new(data: &Path, target: Option<&str>) -> Self {
        let [library, account] = match target {
            Some(id) => target_files(id),
            None => [DRAFT_FILE.into(), config_draft::FILE.into()],
        };
        let library_path = data.join(library);
        let write_path = library_path.clone();
        Self {
            library_path,
            library_state: Mutex::new(None),
            library_writer: Writer::new("draft", move |draft| write_draft(&write_path, draft)),
            account: config_draft::AccountDraft::new(data.join(account)),
        }
    }

    fn kept_draft(&self) -> Option<Draft> {
        self.library_state.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| read_draft(&self.library_path)).clone()
    }

    fn discard_config(&self, a: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct A {
            token: String,
        }
        self.account.discard(args::<A>(a)?.token)?;
        Ok(Value::Null)
    }

    pub(super) fn call(&self, cmd: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match cmd {
            "library_draft" => answer(self.kept_draft()),
            "account_config_draft" => self.account.get(a.clone()),
            "review_account_config_draft" => self.account.review(),
            "discard_account_config_draft" => self.discard_config(a.clone()),
            _ => return None,
        })
    }

    pub(super) fn send(&self, cmd: &str, a: &Value) -> Option<Result<Value, String>> {
        Some(match cmd {
            "set_library_draft" => self.set_library_draft(a.clone()),
            "set_account_config_draft" => self.account.set(a.clone()),
            _ => return None,
        })
    }

    fn flush(&self, timeout: Duration) -> Result<(), String> {
        std::thread::scope(|s| {
            let library = s.spawn(|| self.library_writer.flush(timeout));
            self.account.flush(timeout).and(library.join().unwrap_or_else(|_| Err("draft flush panicked".into())))
        })
    }
}

/// The names in the data dir of the drafts kept for the environment `id`,
/// taken out with it (environments/lifecycle_driver.rs `clear_workspace`).
pub(crate) fn target_files(id: &str) -> [String; 2] {
    use sha2::{Digest, Sha256};
    let suffix = format!("-{:x}", Sha256::digest(id));
    [DRAFT_FILE, config_draft::FILE].map(|name| format!("{}{suffix}.json", name.trim_end_matches(".json")))
}

type DraftsByTarget = std::collections::HashMap<Option<String>, Arc<Drafts>>;

fn all_drafts() -> &'static Mutex<DraftsByTarget> {
    static ALL: OnceLock<Mutex<DraftsByTarget>> = OnceLock::new();
    ALL.get_or_init(Default::default)
}

pub(super) fn drafts_for(target: Option<&str>) -> Arc<Drafts> {
    all_drafts()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(target.map(str::to_owned))
        .or_insert_with(|| Arc::new(Drafts::new(&crate::paths::data_dir(), target)))
        .clone()
}

/// The environment is gone: its drafts are no longer held here, and the
/// threads that write them end.
pub(super) fn retire_drafts(target: &str) {
    if let Some(drafts) = all_drafts().lock().unwrap_or_else(|e| e.into_inner()).remove(&Some(target.to_owned())) {
        drafts.library_writer.retire();
        drafts.account.retire();
    }
}

#[cfg(test)]
pub(super) fn drafts_held_for_test(target: &str) -> bool {
    all_drafts().lock().unwrap().contains_key(&Some(target.to_owned()))
}

pub(super) fn flush_drafts(timeout: Duration) -> Result<(), String> {
    let drafts: Vec<_> = all_drafts().lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
    std::thread::scope(|s| {
        let flushes: Vec<_> = drafts.iter().map(|d| s.spawn(move || d.flush(timeout))).collect();
        let errors: Vec<_> =
            flushes.into_iter().filter_map(|f| f.join().unwrap_or_else(|_| Err("draft flush panicked".into())).err()).collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn editor_setting_defaults_empty_and_round_trips() {
        let parse = |saved: &str| {
            serde_json::from_value::<super::super::WindowSettings>(Value::Object(super::super::kept_of(saved.as_bytes()))).unwrap().prefs
        };
        assert!(parse(r#"{"version":2,"sound":false}"#).editor.is_empty());
        let prefs = WindowPrefs { editor: r#"code --profile "My profile""#.into(), ..WindowPrefs::default() };
        let saved = serde_json::to_string(&prefs).unwrap();
        assert_eq!(parse(&saved), prefs);
    }

    /// An environment's drafts are let go with it, the others' stay.
    #[test]
    fn a_removed_environments_drafts_are_let_go() {
        let (gone, stays) = (crate::secret::random_hex(16), crate::secret::random_hex(16));
        let held = drafts_held_for_test;
        let library = drafts_for(Some(&gone)).library_writer.clone();
        drafts_for(Some(&stays));
        retire_drafts(&gone);
        assert!(!held(&gone) && held(&stays));
        library.put(None);
        assert!(library.flush(Duration::from_millis(50)).is_err(), "nothing writes for it any more");
        retire_drafts(&stays);
    }

    /// A path that fails boundary.rs's checks never reaches the command: not
    /// as a library folder, a library or accounts folder, a trusted folder,
    /// or an account whose limits are asked.
    #[test]
    fn a_bad_path_is_refused_as_it_is_read() {
        for (cmd, args) in [
            ("library_set_folder", json!({ "path": "relative/folder", "listed": true })),
            ("library_set_folder_skill", json!({ "path": "C:/a/../b", "skill": "x", "accounts": null })),
            ("library_set_source", json!({ "path": "not/absolute" })),
            ("set_accounts_root", json!({ "path": "not/absolute" })),
            ("edit_codex_trusted_root", json!({ "root": "nope", "add": true })),
            ("account_limits", json!({ "accountPath": "/not/an/account", "force": false })),
            ("codex_limits", json!({ "accountPath": "relative" })),
        ] {
            let e = crate::corecmd::dispatch(cmd, args).unwrap_err();
            assert!(e.starts_with("bad arguments"), "{cmd}: {e}");
        }
        // Empty is the default, for the two that take one.
        assert!(serde_json::from_value::<crate::boundary::OrEmpty<crate::boundary::AbsPath>>(json!("")).is_ok());
    }

    /// An account switched off for agents is named by a provider Luna has and
    /// a name an account could have; anything else is refused before the
    /// settings are touched.
    #[test]
    fn an_agent_account_switch_takes_only_an_accounts_name() {
        let set = |args| crate::corecmd::dispatch("set_agent_account", args);
        for name in ["", "..", "a/b", r"a\b", "a:b"] {
            let e = set(json!({ "provider": "claude", "name": name, "allowed": false })).unwrap_err();
            assert!(!e.starts_with("bad arguments"), "{name:?} reached the setter's own check: {e}");
        }
        assert!(set(json!({ "provider": "gemini", "name": "work", "allowed": false })).unwrap_err().starts_with("bad arguments"));
        assert!(set(json!({ "provider": "claude", "name": "work" })).unwrap_err().starts_with("bad arguments"));
    }

    #[test]
    fn the_preferences_read_as_the_window_writes_them_and_default_as_the_page() {
        let p: WindowPrefs = serde_json::from_value(json!({ "sound": false, "newChat": { "tools": true } })).unwrap();
        assert_eq!(p, WindowPrefs { sound: false, new_chat: NewChatStart { worktree: true, tools: true }, ..WindowPrefs::default() });
        assert_eq!(serde_json::from_value::<WindowPrefs>(json!({})).unwrap(), WindowPrefs::default());
        assert!(WindowPrefs::default().sound && !WindowPrefs::default().new_chat.tools);
        let back: luna_window::panels::Prefs = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!((back.sound, back.new_chat.worktree, back.new_chat.tools), (false, true, true));
        assert!(set_window_prefs(json!({ "prefs": { "sound": "loud" } })).unwrap_err().starts_with("bad arguments"));
    }

    /// 0.19's choices are taken where `window.json` holds none, never over
    /// one made here or taken before; a key there that does not read is
    /// none, costing only itself, a box only itself.
    #[test]
    fn the_import_takes_0_19s_choices_only_where_none_is_kept() {
        let old = |a: Value| serde_json::from_value::<OldPrefs>(a).unwrap();
        let mut kept = super::super::kept_of(b"{}");
        take_old(&mut kept, &old(json!({ "sound": false, "newChat": { "worktree": false, "tools": true } })));
        assert_eq!(Value::Object(kept.clone()), json!({ "sound": false, "newChat": { "worktree": false, "tools": true } }));
        take_old(&mut kept, &old(json!({ "sound": true, "newChat": { "worktree": true, "tools": false } })));
        let p: WindowPrefs = serde_json::from_value(Value::Object(kept)).unwrap();
        assert_eq!(
            p,
            WindowPrefs { sound: false, new_chat: NewChatStart { worktree: false, tools: true }, ..WindowPrefs::default() },
            "taken once"
        );
        // Chosen here, at the defaults too: Settings writes the sound and the
        // boxes together, and this build says so (`version`).
        let mine = br#"{ "version": 2, "theme": "light", "sound": true, "newChat": { "worktree": true, "tools": false } }"#;
        let mut chosen = super::super::kept_of(mine);
        take_old(&mut chosen, &old(json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "theme": "dark" })));
        assert_eq!(
            Value::Object(chosen),
            json!({ "version": 2, "theme": "light", "sound": true, "newChat": { "worktree": true, "tools": false } })
        );
        // Only the theme chosen: the rest is still 0.19's to give.
        let mut theme = super::super::kept_of(br#"{ "version": 2, "theme": "light" }"#);
        assert_eq!(take_old(&mut theme, &old(json!({ "newChat": { "tools": true }, "theme": "dark" }))), None);
        assert_eq!(Value::Object(theme), json!({ "version": 2, "theme": "light", "newChat": { "tools": true } }));
        // None chosen: 0.19's is taken and said, once.
        let mut none = super::super::kept_of(br#"{ "version": 2, "sound": true }"#);
        assert_eq!(take_old(&mut none, &old(json!({ "theme": "dark" }))), Some(luna_window::ThemePref::Dark));
        assert_eq!(take_old(&mut none, &old(json!({ "theme": "light" }))), None);
        assert_eq!(Value::Object(none), json!({ "version": 2, "sound": true, "theme": "dark" }));
        // One box that does not read leaves the other, which the import does
        // not write over.
        let mut bad =
            super::super::kept_of(br#"{ "version": 2, "theme": "sepia", "sound": "loud", "newChat": { "worktree": false, "tools": 1 } }"#);
        assert_eq!(Value::Object(bad.clone()), json!({ "version": 2, "newChat": { "worktree": false } }));
        take_old(&mut bad, &old(json!({ "sound": false, "newChat": { "worktree": true, "tools": true } })));
        assert_eq!(Value::Object(bad), json!({ "version": 2, "sound": false, "newChat": { "worktree": false, "tools": true } }));
        assert!(import_window_prefs(json!({ "sound": "loud" })).unwrap_err().starts_with("bad arguments"));
        assert!(super::super::kept_of(b"[1]").is_empty() && super::super::kept_of(b"{not json").is_empty());
    }

    /// The 0.20.0 window wrote every key at each write, those never chosen
    /// at their defaults: in its file (no `version`) only a key off its
    /// default is a choice, and 0.19's takes the place of the others.
    #[test]
    fn a_0_20_0_files_defaults_are_no_choice() {
        let old = |a: Value| serde_json::from_value::<OldPrefs>(a).unwrap();
        // The theme was changed in 0.20.0, nothing else.
        let file = br#"{ "theme": "dark", "sound": true, "newChat": { "worktree": true, "tools": false } }"#;
        let mut kept = super::super::kept_of(file);
        assert_eq!(Value::Object(kept.clone()), json!({ "theme": "dark" }));
        let taken = take_old(&mut kept, &old(json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "theme": "light" })));
        assert_eq!(taken, None, "the theme chosen in 0.20.0 stays");
        assert_eq!(Value::Object(kept), json!({ "theme": "dark", "sound": false, "newChat": { "worktree": false, "tools": true } }));
        // Off their defaults in 0.20.0: chosen there, kept.
        let file = br#"{ "theme": "system", "sound": false, "newChat": { "worktree": false, "tools": false } }"#;
        let mut kept = super::super::kept_of(file);
        let taken = take_old(&mut kept, &old(json!({ "sound": true, "newChat": { "worktree": true, "tools": true }, "theme": "dark" })));
        assert_eq!(taken, Some(luna_window::ThemePref::Dark));
        assert_eq!(Value::Object(kept), json!({ "sound": false, "newChat": { "worktree": false, "tools": true }, "theme": "dark" }));
    }

    fn draft(id: &str) -> Draft {
        Draft {
            id: id.into(),
            entry: json!({ "skill": "review" }),
            root: "/lib".into(),
            root_id: "1:2".into(),
            revision: None,
            text: "t".into(),
        }
    }

    /// A forget takes the draft it names alone: one kept since by another
    /// editor stays, so an old offer thrown away loses no newer text.
    #[test]
    fn a_forget_takes_only_the_draft_it_names() {
        assert_eq!(next_draft(Some(draft("new")), None, Some("old")), Some(draft("new")));
        assert_eq!(next_draft(Some(draft("old")), None, Some("old")), None);
        assert_eq!(next_draft(Some(draft("old")), Some(draft("new")), None), Some(draft("new")));
        assert_eq!(next_draft(None, None, Some("old")), None);
    }

    #[test]
    fn account_and_library_drafts_are_private_to_each_target() {
        let dir = std::env::temp_dir().join(format!("luna-scoped-drafts-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let cmd = "set_account_config_draft";
        for (target, text) in [(None, "pc"), (Some("env/a"), "one"), (Some("env/b"), "two")] {
            let drafts = Drafts::new(&dir, target);
            drafts.send(cmd, &json!({"draft": {"accountId": "same account", "text": text}})).unwrap().unwrap();
            drafts.send("set_library_draft", &json!({"draft": Draft { text: text.into(), ..draft("same editor") }})).unwrap().unwrap();
            drafts.flush(Duration::from_secs(10)).unwrap();
        }
        for (target, text) in [(Some("env/b"), "two"), (None, "pc"), (Some("env/a"), "one")] {
            let drafts = Drafts::new(&dir, target);
            assert!(adapt_core_call(&drafts, "set_accounts_root", json!({"path":""}), |_| Err("root unavailable".into())).is_err());
            assert_eq!(drafts.call("account_config_draft", &json!({"accountId":"same account"})).unwrap().unwrap()["text"], text);
            assert_eq!(drafts.call("library_draft", &Value::Null).unwrap().unwrap()["text"], text);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A clear that names no draft clears nothing, the one kept stays; the
    /// command refuses it where it is sent.
    #[test]
    fn a_clear_without_an_id_is_refused() {
        assert_eq!(next_draft(Some(draft("kept")), None, None), Some(draft("kept")));
        let e = drafts_for(None).set_library_draft(json!({ "draft": null })).unwrap_err();
        assert!(e.contains("names no draft"), "{e}");
    }

    /// The draft file is read only as a private plain file of Luna's: a link
    /// at its name, a file others may open, or one too large is not offered.
    #[test]
    fn a_draft_file_not_luna_s_alone_is_not_offered() {
        let dir = std::env::temp_dir().join(format!("luna-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(DRAFT_FILE);
        let json = serde_json::to_vec(&draft("a")).unwrap();
        crate::secret::write_private(&path, &json).unwrap();
        assert_eq!(read_draft(&path), Some(draft("a")));
        // Forged: written as any file is, open to others.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, &json).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        // Everyone may read it: what a temp folder's inherited ACL alone may
        // not say.
        #[cfg(windows)]
        assert!(std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", "*S-1-1-0:(R)"])
            .output()
            .is_ok_and(|o| o.status.success()));
        assert_eq!(read_draft(&path), None);
        std::fs::remove_file(&path).unwrap();
        // A link to a private file elsewhere.
        let real = dir.join("real.json");
        crate::secret::write_private(&real, &json).unwrap();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&real, &path).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&real, &path).is_ok();
        if linked {
            assert_eq!(read_draft(&path), None);
            std::fs::remove_file(&path).unwrap();
        }
        // Too large.
        let big = serde_json::to_vec(&Draft { text: "x".repeat(DRAFT_MAX as usize), ..draft("a") }).unwrap();
        crate::secret::write_private(&path, &big).unwrap();
        assert_eq!(read_draft(&path), None);
        assert_eq!(read_draft(&dir.join("none.json")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
