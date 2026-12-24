//! The new-chat dialog: the place, folder,
//! account (which says the CLI), model, effort, the CLI's modes, Luna's tools,
//! trust, and a worktree where the folder is in git. The settings show what
//! the CLI's own files say for the account in that folder, as the core reads
//! them (`claude_defaults`, `codex_defaults`), in the CLI's keys and words,
//! or, where no file names a model, the CLI's own default; the chat is started
//! with what is picked here alone, and the CLI reads the rest itself. Start
//! chat goes through create.rs, the path the quick chat takes too.
//!
//! Here is what the dialog knows and does; view.rs draws it, say.rs says it
//! in words, keys.rs is its keyboard and targets.rs its places.

mod keys;
mod say;
mod targets;
mod view;

use keys::Keys;
use targets::Stage;
pub(super) use targets::initial_target;
pub(super) use view::spot_of;

use super::choice::{
    self, ClaudeDefaults, ClaudeModel, ClaudeSettings, CodexDefaults, CodexModel, CodexSettings, DEFAULT, ModelEntry, NOT_KNOWN, Setting,
    Settings,
};
use super::create::{self, FolderCheck, Make, key};
use super::{DialogLayer, cmd};
use crate::SessionPaths;
use crate::desktop::{Pick, PickKind};
use crate::dto::{CodexFolderTrust, ProjectTrust};
use crate::host::Attachment;
use crate::kit::OnClick;
use crate::models::Models;
use crate::panels::ask;
use crate::state::FolderStart;
use crate::term::paste::Provider;
use crate::workspace::{Account, provider_label};
use gpui::{AppContext, Context, Entity, Pixels, ScrollHandle, Subscription, WeakEntity, Window, px};
use serde_json::json;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// A new chat's settings of one CLI: what is picked here, which the chat is
/// started with, and what the CLI's files say, which is only shown. A pick is
/// the person's: a change of account or folder never takes it back.
#[derive(Clone, Debug, Default)]
pub struct Draft<P, S> {
    pub picked: P,
    pub said: S,
    /// The account, the folder and the trust given here that the files'
    /// answer is for. A chat cannot be made before that answer arrives.
    pub ready_for: Option<String>,
}

/// What the files said for an account in a folder.
enum Said {
    Claude(ClaudeDefaults),
    Codex(CodexDefaults),
}

/// A folder the dialog offers, as its row reads: its name, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FolderRow {
    pub name: String,
    pub place: String,
    pub path: String,
    /// The chats made in it. One with none can be taken off the list.
    pub chats: usize,
}

/// A path's last part, and the rest of it.
fn split(paths: SessionPaths, path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches(|c| paths.separator(c));
    match trimmed.rfind(|c| paths.separator(c)) {
        _ if trimmed.is_empty() => (path.to_owned(), String::new()),
        // A drive's or the disk's own folder keeps its separator.
        Some(at) if at == 0 || trimmed[..at].ends_with(':') => (trimmed[at + 1..].to_owned(), trimmed[..=at].to_owned()),
        Some(at) => (trimmed[at + 1..].to_owned(), trimmed[..at].to_owned()),
        None => (trimmed.to_owned(), String::new()),
    }
}

/// What a folder, an account and a worktree box were asked about.
#[derive(Clone, Debug, PartialEq)]
struct Check {
    refusal: Option<String>,
    /// A worktree is possible here: the folder is in git.
    worktree_ok: bool,
}

/// gpui scrolls to a row by the list's place in the frame before: the first
/// frame has none yet, and one that moves the list (Browse closing) has the
/// old one. The second is right.
const SHOW_FOLDER: u8 = 2;

pub struct NewChat {
    stage: Stage,
    origin: Attachment,
    models: Models,
    layer: WeakEntity<DialogLayer>,
    /// The opening or browsed folder, carried across a reconnect.
    also: Option<String>,
    pub folder: String,
    /// A row clicked here takes precedence over the opening folder on reconnect.
    folder_picked: bool,
    pub account: Option<Account>,
    pub worktree: bool,
    pub tools: bool,
    pub claude: Draft<ClaudeSettings, ClaudeDefaults>,
    pub codex: Draft<CodexSettings, CodexDefaults>,
    codex_sandbox_unavailable: bool,
    /// What the board's banner says while the core cannot read Luna's
    /// settings. It tells no accounts then and starts nothing, so there is
    /// nothing here to choose or to wait for.
    pub(super) settings_unread: Option<String>,
    claude_models: Option<Vec<ClaudeModel>>,
    codex_models: Option<Vec<CodexModel>>,
    models_for: String,
    /// The model Claude Code runs on where no file names one, as it says
    /// itself, and the draft it was asked for: None while it is asked, and
    /// where it does not say. Only for show.
    claude_default: Option<(String, Option<String>)>,
    pub(super) folder_scroll: ScrollHandle,
    /// How many frames still scroll the chosen folder's row into view
    /// (`SHOW_FOLDER`), where it was chosen elsewhere than on the row itself.
    show_folder: u8,
    /// The height the folder list last had: what is said round it as answers
    /// come takes from it, and would leave the chosen row under its edge.
    list_height: Pixels,
    /// The height of the sentence as last drawn.
    said_height: Rc<Cell<Option<Pixels>>>,
    /// The height of the two lists as last drawn with everything read.
    lists_height: Rc<Cell<Option<Pixels>>>,
    account_scroll: ScrollHandle,
    body_scroll: ScrollHandle,
    keys: Keys,
    /// The trust lookup belongs to one folder and account. A tick also
    /// names the Codex project the dialog showed at that moment.
    trust: Option<(String, CodexFolderTrust)>,
    /// The lookup failed: `trust` lets the chat start, and is not known.
    trust_unread: bool,
    ticked: Option<(String, Option<ProjectTrust>, Attachment)>,
    check: Option<(String, Check)>,
    pub creating: bool,
    pub error: Option<String>,
    /// An account was picked here: the list coming late no longer moves it.
    account_picked: bool,
    /// The drop-down list open: "model", one of the modes (`picked_for`), or
    /// "target".
    pub menu: Option<&'static str>,
    /// Why no chat can be made yet: the chat list has not come
    /// (`Workspace::list_wait`).
    pub list_wait: Option<String>,
    pub(super) browser: Option<(Entity<crate::guest_folders::Browser>, Subscription)>,
    _subs: Vec<Subscription>,
}

impl NewChat {
    pub fn new(models: Models, layer: WeakEntity<DialogLayer>, folder: Option<String>, cx: &mut Context<Self>) -> NewChat {
        let paths = models.host.session_paths();
        let folder = folder.filter(|path| !path.is_empty()).map(|path| paths.expand(&path).into_owned());
        let mut subs = vec![
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| v.target_changed(cx)),
            cx.observe(&models.workspace, |this, _, cx| this.accounts_came(cx)),
            // Which accounts are signed out, as the status bar learns it.
            cx.observe(&models.status, |_, _, cx| cx.notify()),
            cx.observe(&models.core, |v, core, cx| {
                let unread = crate::banner::settings_said(core.read(cx));
                if v.settings_unread != unread {
                    v.settings_unread = unread;
                    v.menu = None;
                    // What was asked meanwhile was refused.
                    v.models_for.clear();
                    v.refresh(cx);
                    cx.notify();
                }
                let unavailable = create::codex_sandbox_unavailable(&v.models, cx);
                if v.codex_sandbox_unavailable != unavailable {
                    v.codex_sandbox_unavailable = unavailable;
                    v.refresh(cx);
                }
            }),
        ];
        let board = crate::workspace::preferences(&models.workspace, cx);
        if board != models.workspace {
            subs.push(cx.observe(&board, |this, _, cx| this.accounts_came(cx)));
        }
        let (start, last) = {
            let ws = models.workspace.read(cx);
            let start = ws.new_chat_folder(folder.as_deref()).unwrap_or_default();
            (start, ws.state.new_chat.last_account.clone())
        };
        let (worktree, tools) = models.workspace.read(cx).start_in(&start);
        let account = models.workspace.read(cx).new_chat_account(last.as_ref());
        let codex_sandbox_unavailable = create::codex_sandbox_unavailable(&models, cx);
        let settings_unread = crate::banner::settings_said(models.core.read(cx));
        let mut dialog = NewChat {
            stage: Stage::of(&models, cx),
            origin: Attachment::capture(&models.host),
            models,
            layer,
            also: folder,
            folder: start,
            folder_picked: false,
            account,
            worktree,
            tools,
            claude: Draft::default(),
            codex: Draft::default(),
            codex_sandbox_unavailable,
            settings_unread,
            claude_models: None,
            codex_models: None,
            models_for: String::new(),
            claude_default: None,
            folder_scroll: ScrollHandle::new(),
            show_folder: SHOW_FOLDER,
            list_height: Pixels::ZERO,
            said_height: Rc::default(),
            lists_height: Rc::default(),
            account_scroll: ScrollHandle::new(),
            body_scroll: ScrollHandle::new(),
            keys: Keys::new(cx),
            trust: None,
            trust_unread: false,
            ticked: None,
            check: None,
            creating: false,
            error: None,
            menu: None,
            account_picked: false,
            list_wait: None,
            browser: None,
            _subs: subs,
        };
        dialog.list_wait = dialog.models.workspace.read(cx).creation_wait(cx);
        if dialog.stage == Stage::Ready {
            dialog.refresh(cx);
        }
        dialog
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    /// The accounts or the chat list came after the dialog opened: the first
    /// account taken, and the last chat's folder, as a dialog opened with
    /// them would.
    fn accounts_came(&mut self, cx: &mut Context<Self>) {
        if self.stage != Stage::Ready {
            // How the place's start goes is told by its workspace too.
            cx.notify();
            return;
        }
        let wait = self.models.workspace.read(cx).creation_wait(cx);
        let list_came = self.list_wait.is_some() && wait.is_none();
        if list_came {
            // Its rows come in above the chosen one too.
            self.show_folder = SHOW_FOLDER;
        }
        if list_came && self.folder.is_empty() {
            let start = self.models.workspace.read(cx).new_chat_folder(self.also.as_deref());
            if let Some(start) = start {
                self.choose_folder(&start, cx);
            }
        }
        // The accounts came first and the first was taken: the list says
        // which the last chat was made on, which wins unless one was picked.
        if list_came && !self.account_picked {
            let ws = self.models.workspace.read(cx);
            let last = ws.state.new_chat.last_account.as_ref().and_then(|a| ws.account_named(a.provider, &a.name));
            if let Some(last) = last.filter(|a| self.account.as_ref() != Some(a)) {
                self.account = Some(last);
                self.refresh(cx);
            }
        }
        self.list_wait = wait;
        if self.account.is_none() {
            let ws = self.models.workspace.read(cx);
            let account = ws.new_chat_account(ws.state.new_chat.last_account.as_ref());
            if account.is_some() {
                self.account = account;
                self.refresh(cx);
            }
        }
        cx.notify();
    }

    /// The accounts the dialog offers, in the list's order.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn accounts(&self, cx: &gpui::App) -> Vec<Account> {
        self.models.workspace.read(cx).accounts().map(<[Account]>::to_vec).unwrap_or_default()
    }

    fn provider(&self) -> Provider {
        self.account.as_ref().map_or(Provider::Claude, |a| a.provider)
    }

    /// What one account and folder are asked about: the draft, trust, the
    /// folder's check. A stale answer is let go of.
    fn key(&self) -> String {
        let a = self.account.as_ref();
        format!("{}\0{}\0{}", a.map_or("claude", |a| key(a.provider)), a.map_or("", |a| a.path.as_str()), self.folder)
    }

    fn draft_key(&self) -> String {
        format!("{}\0{}\0{}", self.account.as_ref().map_or("", |a| a.path.as_str()), self.folder, self.preview_trust().is_some())
    }

    /// The project a Codex chat made now would be told to trust: with it the
    /// project's `.codex/config.toml` is one of the files the chat goes by.
    /// Claude Code reads a project's settings trusted or not.
    fn preview_trust(&self) -> Option<&ProjectTrust> {
        (self.provider() == Provider::Codex && self.trust_it()).then(|| self.trust_project()).flatten()
    }

    /// Asks again for everything that depends on the account and the folder.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.stage != Stage::Ready || self.settings_unread.is_some() {
            return;
        }
        let (folder, Some(account)) = (self.folder.clone(), self.account.clone()) else {
            self.trust = Some((self.key(), CodexFolderTrust { trusted: true, project: None }));
            self.check = Some((self.key(), Check { refusal: None, worktree_ok: false }));
            cx.notify();
            return;
        };
        let host = self.origin.clone();
        let key = self.key();
        let models_asked = self.models_for != account.path;
        if models_asked {
            self.models_for = account.path.clone();
            self.claude_models = None;
            self.codex_models = None;
        }
        // What the files say, and the account's models.
        self.refresh_defaults(cx);
        if models_asked {
            let (host, account) = (host.clone(), account.clone());
            cx.spawn(async move |this, cx| {
                let (claude, codex) = fetch_models(&host, &account).await;
                let _ = this.update(cx, |v, cx| {
                    if host.ensure_current().is_ok() && v.models_for == account.path {
                        v.claude_models = claude.or(v.claude_models.take());
                        v.codex_models = codex.or(v.codex_models.take());
                        v.ask_claude_default(cx);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        // Whether the account trusts the folder.
        if !folder.is_empty() {
            let (host, account, folder, key) = (host.clone(), account.clone(), folder.clone(), key.clone());
            cx.spawn(async move |this, cx| {
                let trusted = create::folder_trust(&host, account.provider, &account.path, &folder).await;
                let unread = trusted.is_err();
                let trusted = trusted.unwrap_or(CodexFolderTrust { trusted: true, project: None });
                let _ = this.update(cx, |v, cx| {
                    if host.ensure_current().is_ok() && v.key() == key {
                        let before = v.preview_trust().cloned();
                        v.trust = Some((key, trusted));
                        v.trust_unread = unread;
                        // Back at a folder ticked before, or its project is
                        // another now: the files are not the ones asked of.
                        if v.preview_trust() != before.as_ref() {
                            v.refresh_defaults(cx);
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.trust = Some((key.clone(), CodexFolderTrust { trusted: true, project: None }));
        }
        // What the chat would meet in the folder, said before Create; and
        // whether a worktree is possible there.
        if !folder.is_empty() {
            let (host, folder, key) = (host, folder, key);
            cx.spawn(async move |this, cx| {
                let asked = ask::<FolderCheck>(&host, cmd::CHAT_FOLDER_CHECK, json!({ "folder": folder, "worktree": false }));
                let check = match asked.await {
                    Ok(c) => Check { refusal: c.refusal, worktree_ok: c.in_git },
                    Err(e) => Check { refusal: Some(e), worktree_ok: false },
                };
                let _ = this.update(cx, |v, cx| {
                    if host.ensure_current().is_ok() && v.key() == key {
                        v.check = Some((key, check));
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.check = Some((key, Check { refusal: None, worktree_ok: false }));
        }
        cx.notify();
    }

    fn refresh_defaults(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account.clone() else { return };
        let (host, folder, draft) = (self.origin.clone(), self.folder.clone(), self.draft_key());
        let trust = self.preview_trust().cloned();
        cx.spawn(async move |this, cx| {
            let got = resolve(&host, &account, &folder, trust.as_ref()).await;
            if host.ensure_current().is_ok() {
                let _ = this.update(cx, |v, cx| {
                    if v.preview_trust() == trust.as_ref() {
                        v.resolved(draft, got, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// The files' answer for `draft`'s account and folder is in.
    fn resolved(&mut self, draft: String, got: Said, cx: &mut Context<Self>) {
        if self.draft_key() == draft {
            match got {
                Said::Claude(said) => (self.claude.said, self.claude.ready_for) = (said, Some(draft)),
                Said::Codex(said) => (self.codex.said, self.codex.ready_for) = (said, Some(draft)),
            }
            self.ask_claude_default(cx);
        }
        cx.notify();
    }

    /// Asks Claude Code which model it runs on by itself, where that is what
    /// the chat would run on. After its list of models: both may take the
    /// one ask of the CLI, and the list is the one needed first.
    fn ask_claude_default(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft_key();
        // The CLI is asked in the folder, so there is one to ask in first.
        let wanted = self.provider() == Provider::Claude
            && !self.folder.is_empty()
            && self.claude_models.is_some()
            && self.settings_ready()
            && self.claude.said.model.is_none()
            && self.claude.said.unread.is_none()
            && self.claude_default.as_ref().is_none_or(|(asked, _)| *asked != draft);
        let Some(account) = self.account.clone().filter(|_| wanted) else { return };
        self.claude_default = Some((draft.clone(), None));
        let (host, args) = (self.origin.clone(), json!({ "accountPath": account.path, "folder": self.folder }));
        cx.spawn(async move |this, cx| {
            // A core that has no such command yet does not say either.
            let model = ask::<Option<String>>(&host, cmd::CLAUDE_DEFAULT_MODEL, args).await.ok().flatten();
            let _ = this.update(cx, |v, cx| {
                if host.ensure_current().is_ok() && v.claude_default.as_ref().is_some_and(|(asked, _)| *asked == draft) {
                    // The files were read before the CLI had listed this
                    // model, so they gave no level for it: read again.
                    let no_level = model.as_ref().is_some_and(|id| !v.claude.said.effort_by_model.contains_key(id));
                    v.claude_default = Some((draft, model));
                    if no_level {
                        v.refresh_defaults(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The model the CLI runs the chat on by itself, by its full id: where
    /// no file names one, and the CLI says which (Codex runs the first of its
    /// list). Shown, never passed.
    fn own_model(&self) -> Option<&str> {
        if !self.settings_ready() || self.unread_file().is_some() {
            return None;
        }
        match self.provider() {
            Provider::Claude if self.claude.said.model.is_none() => {
                self.claude_default.as_ref().filter(|(asked, _)| *asked == self.draft_key())?.1.as_deref()
            }
            Provider::Codex if self.codex.said.model.is_none() => self.codex_models.as_ref()?.first().map(|m| m.slug.as_str()),
            _ => None,
        }
    }

    /// What was picked for `field`: a model, an effort, or one of the CLI's
    /// modes (`perm`; `approval`, `reviewer`, `sandbox`).
    pub fn picked_for(&self, field: &str) -> Option<&str> {
        let (claude, codex) = (&self.claude.picked, &self.codex.picked);
        let of_claude = self.provider() == Provider::Claude;
        match field {
            "model" => if of_claude { &claude.model } else { &codex.model }.as_deref(),
            "effort" => Some(if of_claude { claude.effort.as_str() } else { codex.effort.as_str() }).filter(|e| !e.is_empty()),
            "perm" => claude.perm.as_deref(),
            "approval" => codex.approval.as_deref(),
            "reviewer" => codex.reviewer.as_deref(),
            _ => codex.sandbox.as_deref(),
        }
    }

    /// What the files say for `field`, where nothing is picked: None for what
    /// they do not set, and until they have answered for this account and
    /// folder. An effort is that of the model the chat runs on.
    pub fn said_for(&self, field: &str) -> Option<Setting> {
        if !self.settings_ready() {
            return None;
        }
        let (claude, codex) = (&self.claude.said, &self.codex.said);
        let model = self.picked_for("model").or_else(|| self.own_model());
        match (self.provider(), field) {
            (Provider::Claude, "model") => claude.model.clone(),
            (Provider::Claude, "effort") => claude.effort_on(model).cloned(),
            (Provider::Claude, _) => claude.permission_mode.clone(),
            (Provider::Codex, "model") => codex.model.clone(),
            (Provider::Codex, "effort") => codex.effort_on(model, self.codex_models.as_deref().unwrap_or_default()),
            (Provider::Codex, "approval") => codex.approval.clone(),
            (Provider::Codex, "reviewer") => codex.reviewer.clone(),
            (Provider::Codex, _) => codex.sandbox.clone(),
        }
    }

    /// What the chat would run with, as `field`'s control shows it. A value
    /// a file gives under another key is no value of this one.
    pub fn shown_for(&self, field: &str) -> Option<String> {
        let of_this_key = |s: &Setting| field == "effort" || s.key.is_none();
        self.picked_for(field)
            .map(str::to_owned)
            .or_else(|| self.said_for(field).filter(of_this_key).map(|s| s.value))
            .or_else(|| self.own_model().filter(|_| field == "model").map(str::to_owned))
    }

    /// What the chat will run with for `field`, under whichever key: a pick,
    /// else what the files set. None for that where one of them did not read,
    /// which may set another.
    fn in_force(&self, field: &str) -> Option<Setting> {
        let own = |value: &str| Setting { value: value.to_owned(), source: String::new(), key: None };
        let said = || self.said_for(field).filter(|_| self.unread_file().is_none());
        self.picked_for(field).map(own).or_else(said).or_else(|| self.own_model().filter(|_| field == "model").map(own))
    }

    // ------------------------------------------------------------- choices

    /// Another folder: the boxes start the way its own start does, so a flip
    /// made for the first was not made for this one. One made before there
    /// was a folder was made for the chat, and stays.
    pub fn choose_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let flipped = self.folder.is_empty() && self.flipped("tools", cx);
        self.folder = self.models.host.session_paths().expand(path).into_owned();
        let (worktree, tools) = self.models.workspace.read(cx).start_in(&self.folder);
        self.worktree = worktree;
        self.tools = if flipped { self.tools } else { tools };
        self.error = None;
        self.show_folder = SHOW_FOLDER;
        self.refresh(cx);
    }

    fn reconnect_folder(&self) -> Option<String> {
        if self.folder_picked { Some(self.folder.clone()) } else { self.also.clone() }
    }

    pub fn choose_account(&mut self, account: Account, cx: &mut Context<Self>) {
        self.account_picked = true;
        self.menu = None;
        self.account = Some(account);
        self.error = None;
        self.refresh(cx);
    }

    /// `value` for this chat, in the CLI's own word; None goes back to what
    /// the CLI's files say, and the chat is started with no flag for it.
    pub fn pick(&mut self, field: &str, value: Option<&str>, cx: &mut Context<Self>) {
        self.menu = None;
        let own = value.map(str::to_owned);
        let (claude, codex) = (&mut self.claude.picked, &mut self.codex.picked);
        let of_claude = self.account.as_ref().is_none_or(|a| a.provider == Provider::Claude);
        match field {
            "model" => *if of_claude { &mut claude.model } else { &mut codex.model } = own,
            "effort" => *if of_claude { &mut claude.effort } else { &mut codex.effort } = own.unwrap_or_default(),
            "perm" => claude.perm = own,
            "approval" => codex.approval = own,
            "reviewer" => codex.reviewer = own,
            "sandbox" if self.codex_sandbox_unavailable && value.is_some_and(|v| v != choice::FULL_ACCESS) => {}
            "sandbox" => {
                codex.network &= value == Some(choice::READ_ONLY);
                codex.sandbox = own;
            }
            _ => log::warn!("new chat: no setting {field}"),
        }
        cx.notify();
    }

    /// The network on or off in the `read-only` sandbox picked here.
    pub fn pick_network(&mut self, on: bool, cx: &mut Context<Self>) {
        let codex = &mut self.codex.picked;
        codex.network = on && codex.sandbox.as_deref() == Some(choice::READ_ONLY);
        cx.notify();
    }

    /// How the boxes start in this folder: its own start, else Settings'.
    fn folder_start(&self, cx: &gpui::App) -> (bool, bool) {
        self.models.workspace.read(cx).start_in(&self.folder)
    }

    /// The folder keeps a start of its own.
    fn kept_here(&self, cx: &gpui::App) -> bool {
        self.models.workspace.read(cx).state.folder_at(&self.folder).is_some_and(|f| f.start.is_some())
    }

    /// Whether the box `which` ("worktree" or "tools") is not as it starts in
    /// this folder. A worktree box not shown (the folder is not in git) is no
    /// flip.
    fn flipped(&self, which: &str, cx: &gpui::App) -> bool {
        let (worktree, tools) = self.folder_start(cx);
        if which == "tools" { self.tools != tools } else { self.worktree_shown() && self.worktree != worktree }
    }

    /// "Back": the box as the folder starts it.
    pub fn box_back(&mut self, which: &str, cx: &mut Context<Self>) {
        let (worktree, tools) = self.folder_start(cx);
        if which == "tools" {
            self.tools = tools;
        } else {
            self.worktree = worktree;
        }
        cx.notify();
    }

    /// "Keep for <folder>": the box as it is becomes how it starts in this
    /// folder. The other box's start stays what it was
    /// (`Workspace::keep_start` drops a start that is Settings' anyway).
    pub fn keep_box(&mut self, which: &str, cx: &mut Context<Self>) {
        let (worktree, tools) = self.folder_start(cx);
        let start = match which {
            "tools" => FolderStart { worktree, tools: self.tools },
            _ => FolderStart { worktree: self.worktree, tools },
        };
        let folder = self.folder.clone();
        self.models.workspace.update(cx, |w, cx| w.keep_start(&folder, start, cx));
        cx.notify();
    }

    pub fn tick_trust(&mut self, cx: &mut Context<Self>) {
        self.ticked = (!self.trust_it()).then(|| (self.key(), self.trust_project().cloned(), self.origin.clone()));
        if self.provider() == Provider::Codex {
            self.codex.ready_for = None;
            self.refresh_defaults(cx);
        }
        cx.notify();
    }

    pub(super) fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage != Stage::Ready {
            return;
        }
        if self.browser.take().is_some() {
            cx.notify();
            return;
        }
        // An explicit new browse after reconnect starts with fresh
        // choices, including trust, even if the same folder is listed.
        if self.origin.ensure_current().is_err() {
            if !self.models.host.attachment_current() || self.creating {
                return;
            }
            *self = Self::new(self.models.clone(), self.layer.clone(), self.reconnect_folder(), cx);
        }
        let target = self.origin.clone();
        if target.session_paths().is_guest() {
            let initial = if self.folder.is_empty() { SessionPaths::PROJECTS } else { &self.folder };
            let browser = cx.new(|cx| crate::guest_folders::Browser::new(self.models.clone(), initial, window, cx));
            let sub = cx.subscribe(&browser, |v, _, picked: &crate::guest_folders::Picked, cx| {
                v.browser = None;
                if v.origin.ensure_current().is_ok() {
                    v.picked(&picked.0, cx);
                }
            });
            self.browser = Some((browser, sub));
            cx.notify();
            return;
        }
        let pick = Pick { kind: PickKind::Folder, title: Some("Folder for the new chat".to_owned()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| match picked.await {
            Ok(Some(path)) => {
                let _ = this.update(cx, |v, cx| {
                    if v.stage == Stage::Ready && target.ensure_current().is_ok() {
                        v.picked(&path.to_string_lossy(), cx);
                    }
                });
            }
            Ok(None) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        })
        .detach();
    }

    /// A folder looked for is one that will be looked for again, even if
    /// this dialog is closed now.
    pub fn picked(&mut self, path: &str, cx: &mut Context<Self>) {
        let path = self.models.host.session_paths().expand(path);
        let saved = self.models.workspace.update(cx, |w, cx| w.remember_folder(&path, cx));
        self.also = Some(saved.clone());
        self.choose_folder(&saved, cx);
    }

    fn forget(&mut self, path: &str, cx: &mut Context<Self>) {
        let gone = self.models.workspace.update(cx, |w, cx| w.forget_folder(path, cx));
        if gone {
            let paths = self.models.host.session_paths();
            if self.also.as_deref().is_some_and(|also| paths.same(also, path)) {
                self.also = None;
            }
            if paths.same(&self.folder, path) {
                self.folder_picked = false;
                self.choose_folder("", cx);
            }
        }
        cx.notify();
    }

    // -------------------------------------------------------------- state

    fn folder_trust(&self) -> Option<&CodexFolderTrust> {
        self.trust.as_ref().filter(|(k, _)| *k == self.key()).map(|(_, t)| t)
    }

    fn trusted(&self) -> Option<bool> {
        self.folder_trust().map(|t| t.trusted)
    }

    fn trust_project(&self) -> Option<&ProjectTrust> {
        self.folder_trust()?.project.as_ref()
    }

    fn trust_it(&self) -> bool {
        self.trusted() == Some(false)
            && self.ticked.as_ref().is_some_and(|(key, project, scope)| {
                scope.ensure_current().is_ok() && *key == self.key() && project.as_ref() == self.trust_project()
            })
    }

    /// Claude Code cannot show its trust prompt in a worktree it makes: such
    /// a chat needs the folder trusted first, or no worktree.
    fn trust_needed(&self) -> bool {
        self.provider() == Provider::Claude && self.worktree_on() && self.trusted() == Some(false) && !self.trust_it()
    }

    fn check(&self) -> Option<&Check> {
        self.check.as_ref().filter(|(k, _)| *k == self.key()).map(|(_, c)| c)
    }

    /// The worktree box is shown: the folder is in git.
    fn worktree_shown(&self) -> bool {
        self.check().is_some_and(|c| c.worktree_ok)
    }

    /// The worktree box is shown, and on.
    fn worktree_on(&self) -> bool {
        self.worktree && self.worktree_shown()
    }

    fn settings_ready(&self) -> bool {
        let want = Some(self.draft_key());
        match self.provider() {
            Provider::Claude => self.claude.ready_for == want,
            Provider::Codex => self.codex.ready_for == want,
        }
    }

    /// What the files set for this draft, or how its folder is, is still
    /// being read.
    fn reads(&self) -> bool {
        !self.settings_ready() || (!self.folder.is_empty() && self.check().is_none())
    }

    pub fn can_create(&self) -> bool {
        self.stage == Stage::Ready
            && self.settings_unread.is_none()
            && self.origin.ensure_current().is_ok()
            && !self.folder.is_empty()
            && self.account.is_some()
            && self.trusted().is_some()
            && !self.trust_needed()
            && self.check().is_some_and(|c| c.refusal.is_none())
            && self.settings_ready()
            && !(self.codex_sandbox_unavailable
                && self.provider() == Provider::Codex
                && choice::codex_sandbox_blocked(&self.codex.picked, self.codex.said.own_sandbox))
            && !self.creating
            && self.list_wait.is_none()
    }

    fn settings(&self) -> Settings {
        match self.provider() {
            Provider::Claude => Settings::Claude(self.claude.picked.clone()),
            Provider::Codex => Settings::Codex(self.codex.picked.clone()),
        }
    }

    /// Esc: the open list goes first, then the folder browser; nothing closes
    /// while a chat is made.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(menu) = self.menu.take() {
            self.back_to(spot_of(menu), window, cx);
        } else if self.browser.is_some() {
            self.close_browser(window, cx);
        } else {
            return !self.creating;
        }
        cx.notify();
        false
    }

    /// Enter: the control's the keyboard is on, else what the dialog's main
    /// button does. In the folder browser it goes to the path typed. With a
    /// list open, it closes the list, as Esc does, and makes nothing: what
    /// the list shows is not chosen yet.
    pub fn confirm(&mut self, home: &gpui::FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((browser, _)) = &self.browser {
            if !browser.update(cx, |b, cx| b.enter(window, cx)) {
                cx.propagate();
            }
        } else if self.on_control(home, window, cx) {
            cx.propagate();
        } else if self.menu.take().is_some() {
            cx.notify();
        } else {
            self.create(window, cx);
        }
    }

    fn close_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browser = None;
        self.back_to(view::FOLDER, window, cx);
        cx.notify();
    }

    pub fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_create() || !self.connected(cx) {
            return;
        }
        let Some(account) = self.account.clone() else { return };
        let mut make = Make::new(&self.folder, account, self.settings());
        make.worktree = self.worktree_on();
        make.tools = self.tools;
        let host = self.origin.clone();
        if self.trust_it() && self.ticked.as_ref().is_some_and(|(_, _, consent)| consent.same(&host)) {
            make.trust = make.account.provider == Provider::Claude;
            make.codex_trust = self.trust_project().cloned();
        }
        self.creating = true;
        self.error = None;
        let models = self.models.clone();
        let layer = self.layer.clone();
        let handle = window.window_handle();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let made = create::create(&models, &host, make, cx).await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |v, cx| {
                    v.creating = false;
                    match made {
                        Ok(_) => {
                            let id = cx.entity_id();
                            let _ = layer.update(cx, |l, cx| l.close_done(id, window, cx));
                        }
                        Err(e) => {
                            crate::diagnostics::report("dialog-action-failed", "create-chat", 1);
                            v.error = Some(e);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
    }
}

/// The files' answer for an account in a folder.
async fn resolve(host: &Attachment, account: &Account, folder: &str, trust: Option<&ProjectTrust>) -> Said {
    let mut args = json!({ "accountPath": account.path, "folder": folder });
    // No answer is not nothing set: the dialog says that it does not know.
    let unread = |why: String| {
        log::warn!("new chat: the settings of {} did not read: {why}", account.name);
        Some("the account's settings".to_owned())
    };
    match account.provider {
        Provider::Claude => Said::Claude(
            ask(host, cmd::CLAUDE_DEFAULTS, args).await.unwrap_or_else(|e| ClaudeDefaults { unread: unread(e), ..Default::default() }),
        ),
        Provider::Codex => {
            if let Some(trust) = trust {
                args["trustFolder"] = json!(trust);
            }
            Said::Codex(
                ask(host, cmd::CODEX_DEFAULTS, args).await.unwrap_or_else(|e| CodexDefaults { unread: unread(e), ..Default::default() }),
            )
        }
    }
}

/// The account's models: asked of the CLI where its catalog does not say,
/// which takes seconds, so the dialog is usable without them meanwhile.
async fn fetch_models(host: &Attachment, account: &Account) -> (Option<Vec<ClaudeModel>>, Option<Vec<CodexModel>>) {
    match account.provider {
        Provider::Claude => {
            let m = ask::<Vec<ClaudeModel>>(host, cmd::CLAUDE_MODELS, json!({ "accountPath": account.path })).await;
            (Some(m.unwrap_or_default()), None)
        }
        Provider::Codex => {
            let m = ask::<Vec<CodexModel>>(host, cmd::CODEX_MODELS, json!({ "accountPath": account.path })).await;
            (None, Some(m.unwrap_or_default()))
        }
    }
}

impl NewChat {
    /// Scrolls the chosen folder's row into view, as long as `show_folder`
    /// says, and where it was in view before the list got shorter.
    fn scroll_to_folder(&mut self, cx: &mut Context<Self>) {
        let list = self.folder_scroll.bounds();
        let was = std::mem::replace(&mut self.list_height, list.size.height);
        if self.show_folder == 0 && was == list.size.height {
            return;
        }
        let paths = self.models.host.session_paths();
        let Some(row) = self.folder_rows(cx).iter().position(|row| paths.same(&row.path, &self.folder)) else { return };
        let end = self.folder_scroll.bounds_for_item(row).map(|row| row.bottom() + self.folder_scroll.offset().y);
        if self.show_folder == 0 && end.is_none_or(|end| end > list.top() + was + px(1.)) {
            return;
        }
        self.show_folder = self.show_folder.saturating_sub(1);
        self.folder_scroll.scroll_to_item(row);
        if self.show_folder > 0 {
            // Said while this frame is drawn, it would not be heard.
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = this.update(cx, |_, cx| cx.notify());
            });
        }
    }

    /// The folders offered, by name and then by where they are: whichever is
    /// chosen, the rows stay where they are. So the last chat's folder, chosen
    /// as the dialog opened, keeps its row too where the list does not have it.
    pub(super) fn folder_rows(&self, cx: &gpui::App) -> Vec<FolderRow> {
        let selected = (!self.folder.is_empty()).then_some(self.folder.as_str());
        let paths = self.models.host.session_paths();
        let workspace = self.models.workspace.read(cx);
        let last = workspace.state.new_chat.last_folder.as_deref().filter(|path| !path.is_empty()).map(|path| paths.expand(path));
        let offered = workspace.offered_folders(selected, self.also.as_deref().or(last.as_deref()));
        let mut rows: Vec<_> = offered
            .map(|path| {
                let (name, place) = split(paths, path);
                FolderRow {
                    name: paths.full_display(&name).into_owned(),
                    place: paths.display(&place).into_owned(),
                    path: path.to_owned(),
                    chats: workspace.state.folder_at(path).map_or(0, |f| f.chats.len()),
                }
            })
            .collect();
        // Rows that read the same go by the path, spelled as the chosen one is.
        rows.sort_by_cached_key(|row| (row.name.to_lowercase(), row.place.to_lowercase(), paths.expand(&row.path).to_lowercase()));
        rows
    }

    /// How an account is called in the dialog's lines.
    fn full_name(a: &Account) -> String {
        format!("{}/{}", key(a.provider), a.name)
    }

    /// That line where the files give no value. A model or an effort may be
    /// theirs all the same: an `ANTHROPIC_MODEL`, or a level saved for the
    /// model an alias stands for, which the core leaves to the CLI.
    pub(super) fn unsaid_line(&self, field: &str) -> String {
        let cli = provider_label(self.provider());
        match field {
            _ if !self.settings_ready() => "reading the settings...".to_owned(),
            _ if self.unread_file().is_some() => format!("{NOT_KNOWN}: {cli} goes by its files"),
            "model" if self.own_model().is_some() => format!("{cli}'s own default: no settings file names a model"),
            "model" => format!("{cli} picks the model"),
            "effort" => format!("{cli} picks the level"),
            _ => format!("no settings file sets it: {cli} picks"),
        }
    }

    /// The model drop-down's lines for the account's CLI.
    pub fn model_entries(&self) -> Vec<ModelEntry> {
        let (picked, said, unset) = (self.picked_for("model"), self.said_for("model"), self.unset("model"));
        let unset = unset.as_str();
        match self.provider() {
            Provider::Claude => {
                choice::claude_model_entries(self.claude_models.as_deref().unwrap_or_default(), picked, said.as_ref(), unset)
            }
            Provider::Codex => choice::codex_model_entries(self.codex_models.as_deref().unwrap_or_default(), picked, said.as_ref(), unset),
        }
    }

    /// The hint each of the chosen model's levels carries, as the CLI's model
    /// list gives it: none for a model the list does not know.
    pub fn effort_hints(&self) -> HashMap<String, String> {
        let Some(model) = self.shown_for("model") else { return HashMap::new() };
        match self.provider() {
            Provider::Claude => self.claude_models.iter().flatten().find(|m| m.is(&model)).map(|m| m.effort_hints.clone()),
            Provider::Codex => self.codex_models.iter().flatten().find(|m| m.slug == model).map(|m| m.effort_hints.clone()),
        }
        .unwrap_or_default()
    }

    /// A settings file of the account's CLI that did not read.
    fn unread_file(&self) -> Option<&String> {
        match self.provider() {
            Provider::Claude => self.claude.said.unread.as_ref(),
            Provider::Codex => self.codex.said.unread.as_ref(),
        }
        .filter(|_| self.settings_ready())
    }

    /// What `field` is called where no file Luna read sets it: the CLI's own
    /// default, a model by its name where the CLI says it.
    fn unset(&self, field: &str) -> String {
        if self.unread_file().is_some() {
            return NOT_KNOWN.to_owned();
        }
        if field != "model" {
            return format!("{}'s default", provider_label(self.provider()));
        }
        let Some(id) = self.own_model() else { return DEFAULT.to_owned() };
        let name = match self.provider() {
            Provider::Claude => self.claude_models.iter().flatten().find(|m| m.is(id)).map(|m| m.display_name.as_str()),
            Provider::Codex => self.codex_models.iter().flatten().find(|m| m.slug == id).map(|m| m.display_name.as_str()),
        };
        format!("{DEFAULT} · {}", name.unwrap_or(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_by_its_last_part_and_where_it_is() {
        let of = |paths, path| split(paths, path);
        assert_eq!(of(SessionPaths::ThisPc, "E:\\Projects\\luna\\"), ("luna".into(), "E:\\Projects".into()));
        assert_eq!(of(SessionPaths::ThisPc, "/home/me/repo"), ("repo".into(), "/home/me".into()));
        assert_eq!(of(SessionPaths::ThisPc, "E:/luna"), ("luna".into(), "E:/".into()));
        assert_eq!(of(SessionPaths::ThisPc, "/srv"), ("srv".into(), "/".into()));
        assert_eq!(of(SessionPaths::ThisPc, "/"), ("/".into(), String::new()));
        assert_eq!(of(SessionPaths::ThisPc, "repo"), ("repo".into(), String::new()));
        assert_eq!(of(SessionPaths::GuestLinux(1), r"/work/Foo\Bar"), (r"Foo\Bar".into(), "/work".into()));
    }
}
