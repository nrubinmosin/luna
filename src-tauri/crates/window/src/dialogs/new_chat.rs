//! The new-chat dialog: target, folder,
//! account (which says the CLI), model, effort, the CLI's modes, Luna's tools,
//! trust, and a worktree where the folder is in git. Everything opens on what
//! the CLI's own settings files say for the account in that folder, asked of
//! the core as the page asked (`claude_defaults`, `codex_defaults`); a value
//! changed here is for this chat only. Create goes through create.rs, the
//! path the quick chat takes too.

mod targets;

use targets::Stage;
pub(super) use targets::initial_target;

use super::choice::{
    self, AUTO_REVIEW_SANDBOX, CODEX_APPROVALS, CODEX_EFFORTS, CODEX_SANDBOXES, ClaudeDefaults, ClaudeModel, ClaudeSettings, CodexDefaults,
    CodexModel, CodexSettings, ModelEntry, Origins, PERMS, Setting, Settings, codex_mode_label, effort_from_setting, model_label_of,
};
use super::create::{self, FolderCheck, Make, key};
use super::{DialogLayer, cmd};
use crate::SessionPaths;
use crate::desktop::{Pick, PickKind};
use crate::dto::{CodexFolderTrust, CodexOwnSandbox, ProjectTrust};
use crate::host::Attachment;
use crate::kit::{self as ui, DropItem, Dropdown, OnClick, Tipped, Tone};
use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use crate::selector::Selector;
use crate::state::FolderStart;
use crate::term::paste::Provider;
use crate::theme::Palette;
use crate::workspace::{Account, provider_label};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The settings a new chat will open on, for one CLI: what the files say
/// (`resolved`, with `origins` naming the file per field) and what the dialog
/// shows now (`settings`), the same until a control is touched. A touched
/// control is the person's: resolving again after a change of account or
/// folder never takes it back.
#[derive(Clone, Debug)]
pub struct Draft<S> {
    pub settings: S,
    pub resolved: S,
    pub origins: Origins,
    pub touched: HashSet<&'static str>,
    /// The account and folder the files' answer is for. A chat cannot be made
    /// before that answer arrives.
    pub ready_for: Option<String>,
}

impl<S: Clone> Draft<S> {
    fn new(stock: S) -> Draft<S> {
        Draft { settings: stock.clone(), resolved: stock, origins: Origins::new(), touched: HashSet::new(), ready_for: None }
    }
}

/// What the files said for an account in a folder, and the account's models.
struct Resolved {
    claude: Option<(ClaudeSettings, Origins, HashMap<String, Setting>)>,
    codex: Option<(CodexSettings, Origins, CodexOwnSandbox)>,
}

/// The settings `account` opens on in `folder`, for a start with no dialog
/// (the quick chat's, a helper's).
pub(crate) async fn defaults_of(host: &Attachment, account: &Account, folder: &str) -> (Settings, CodexOwnSandbox) {
    let args = json!({ "accountPath": account.path, "folder": folder });
    match account.provider {
        Provider::Claude => {
            let dto = ask::<ClaudeDefaults>(host, cmd::CLAUDE_DEFAULTS, args).await.ok();
            (Settings::Claude(choice::claude_settings(dto.as_ref()).0), CodexOwnSandbox::Unknown)
        }
        Provider::Codex => {
            let dto = ask::<CodexDefaults>(host, cmd::CODEX_DEFAULTS, args).await.ok();
            (Settings::Codex(choice::codex_settings(dto.as_ref()).0), dto.map(|d| d.own_sandbox).unwrap_or_default())
        }
    }
}

/// A folder's last two parts, "parent / leaf".
fn tail2(paths: SessionPaths, path: &str) -> (String, String) {
    let parts: Vec<&str> = path.trim_end_matches(|c| paths.separator(c)).split(|c| paths.separator(c)).filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [] => (String::new(), path.to_owned()),
        [leaf] => (String::new(), (*leaf).to_owned()),
        [.., parent, leaf] => ((*parent).to_owned(), (*leaf).to_owned()),
    }
}

/// What a folder, an account and a worktree box were asked about.
#[derive(Clone, Debug, PartialEq)]
struct Check {
    refusal: Option<String>,
    /// A worktree is possible here: the folder is in git.
    worktree_ok: bool,
}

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
    pub claude: Draft<ClaudeSettings>,
    pub codex: Draft<CodexSettings>,
    codex_sandbox_unavailable: bool,
    codex_own_sandbox: CodexOwnSandbox,
    /// The sandbox `auto-review` took over, to go back to when another
    /// approval is picked: the one picked by hand, or None for the files'.
    sandbox_before_auto: Option<Option<String>>,
    claude_models: Option<Vec<ClaudeModel>>,
    codex_models: Option<Vec<CodexModel>>,
    models_for: String,
    by_model: HashMap<String, Setting>,
    /// The trust lookup belongs to one folder and account. A tick also
    /// names the Codex project the dialog showed at that moment.
    trust: Option<(String, CodexFolderTrust)>,
    ticked: Option<(String, Option<ProjectTrust>, Attachment)>,
    check: Option<(String, Check)>,
    pub creating: bool,
    pub error: Option<String>,
    /// An account was picked here: the list coming late no longer moves it.
    account_picked: bool,
    /// The drop-down list open: "account" or "model".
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
            cx.observe(&models.core, |v, _, cx| {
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
            claude: Draft::new(choice::claude_stock()),
            codex: Draft::new(choice::codex_stock()),
            codex_sandbox_unavailable,
            codex_own_sandbox: CodexOwnSandbox::Unknown,
            sandbox_before_auto: None,
            claude_models: None,
            codex_models: None,
            models_for: String::new(),
            by_model: HashMap::new(),
            trust: None,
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
            return;
        }
        let wait = self.models.workspace.read(cx).creation_wait(cx);
        let list_came = self.list_wait.is_some() && wait.is_none();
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

    fn preview_trust(&self) -> Option<&ProjectTrust> {
        (self.codex_sandbox_unavailable && self.provider() == Provider::Codex && self.trust_it()).then(|| self.trust_project()).flatten()
    }

    /// Asks again for everything that depends on the account and the folder.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.stage != Stage::Ready {
            return;
        }
        let (folder, Some(account)) = (self.folder.clone(), self.account.clone()) else {
            self.trust = Some((self.key(), CodexFolderTrust { trusted: true, project: None }));
            self.check = Some((self.key(), Check { refusal: None, worktree_ok: false }));
            cx.notify();
            return;
        };
        if folder.is_empty() {
            cx.notify();
            return;
        }
        let host = self.origin.clone();
        let key = self.key();
        let models_asked = self.models_for != account.path;
        if models_asked {
            self.models_for = account.path.clone();
            self.claude_models = None;
            self.codex_models = None;
        }
        // The settings the files give, and the account's models.
        self.refresh_defaults(cx);
        if models_asked {
            let (host, account) = (host.clone(), account.clone());
            cx.spawn(async move |this, cx| {
                let (claude, codex) = fetch_models(&host, &account).await;
                let _ = this.update(cx, |v, cx| {
                    if host.ensure_current().is_ok() && v.models_for == account.path {
                        v.claude_models = claude.or(v.claude_models.take());
                        v.codex_models = codex.or(v.codex_models.take());
                        v.settle_claude();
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
                let trusted = create::folder_trust(&host, account.provider, &account.path, &folder)
                    .await
                    .unwrap_or(CodexFolderTrust { trusted: true, project: None });
                let _ = this.update(cx, |v, cx| {
                    if host.ensure_current().is_ok() && v.key() == key {
                        v.trust = Some((key, trusted));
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
    fn resolved(&mut self, draft: String, got: Resolved, cx: &mut Context<Self>) {
        if self.draft_key() == draft {
            if let Some((values, origins, by_model)) = got.claude {
                let d = &mut self.claude;
                let before = d.settings.clone();
                d.resolved = values.clone();
                d.origins = origins;
                d.settings = ClaudeSettings {
                    model: if d.touched.contains("model") { before.model } else { values.model },
                    effort: if d.touched.contains("effort") { before.effort } else { values.effort },
                    perm: if d.touched.contains("perm") { before.perm } else { values.perm },
                };
                d.ready_for = Some(draft.clone());
                self.by_model = by_model;
            }
            if let Some((values, origins, own_sandbox)) = got.codex {
                self.codex_own_sandbox = own_sandbox;
                let d = &mut self.codex;
                let before = d.settings.clone();
                d.resolved = values.clone();
                d.origins = origins;
                let approval = if d.touched.contains("approval") {
                    before.approval
                } else if d.touched.contains("sandbox") && values.approval == "auto-review" {
                    choice::CODEX_OWN.to_owned()
                } else {
                    values.approval
                };
                let sandbox = if approval == "auto-review" {
                    AUTO_REVIEW_SANDBOX.to_owned()
                } else if d.touched.contains("sandbox") {
                    before.sandbox
                } else if d.resolved.approval == "auto-review" {
                    choice::CODEX_OWN.to_owned()
                } else {
                    values.sandbox
                };
                d.settings = CodexSettings {
                    model: if d.touched.contains("model") { before.model } else { values.model },
                    effort: if d.touched.contains("effort") { before.effort } else { values.effort },
                    approval,
                    sandbox,
                };
                d.ready_for = Some(draft);
            }
        }
        self.settle_claude();
        cx.notify();
    }

    fn claude_list(&self) -> Vec<ClaudeModel> {
        match &self.claude_models {
            Some(m) if !m.is_empty() => m.clone(),
            _ => choice::stock_models(),
        }
    }

    fn listed_claude(&self) -> Option<ClaudeModel> {
        self.claude_list().into_iter().find(|m| model_label_of(&m.slug) == self.claude.settings.model)
    }

    /// Claude Code keeps effort per model: a model picked here starts on the
    /// level the core gives it, or on none for the CLI to pick. A level picked
    /// by hand stays as picked: what a model takes is the CLI's to say.
    fn settle_claude(&mut self) {
        let listed = self.listed_claude();
        let slug = listed.as_ref().map_or_else(|| self.claude.settings.model.to_lowercase(), |m| m.slug.clone());
        let own = self.by_model.get(&slug).cloned();
        let own = own.and_then(|o| Some((effort_from_setting(&o.value)?, o)));
        let d = &mut self.claude;
        d.resolved.effort = own.as_ref().map(|(level, _)| level.clone()).unwrap_or_default();
        match own {
            None => d.origins.remove("effort"),
            Some((_, own)) => {
                let said = choice::claude_source(&own.source);
                d.origins.insert("effort", own.key.map_or(said.clone(), |k| format!("{said}, {k}")))
            }
        };
        if !d.touched.contains("effort") {
            d.settings.effort = d.resolved.effort.clone();
        }
    }

    // ------------------------------------------------------------- choices

    /// Another folder: the boxes start the way its own start does, so a flip
    /// made for the first was not made for this one.
    pub fn choose_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.folder = self.models.host.session_paths().expand(path).into_owned();
        let (worktree, tools) = self.models.workspace.read(cx).start_in(&self.folder);
        self.worktree = worktree;
        self.tools = tools;
        self.error = None;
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

    /// The model chosen already, picked again, changes nothing: it is not
    /// the person's yet.
    pub fn pick_claude_model(&mut self, label: &str, cx: &mut Context<Self>) {
        self.menu = None;
        if self.claude.settings.model == label {
            cx.notify();
            return;
        }
        self.claude.settings.model = label.to_owned();
        self.claude.touched.insert("model");
        self.settle_claude();
        cx.notify();
    }

    pub fn pick_codex_model(&mut self, slug: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        if self.codex.settings.model == slug {
            cx.notify();
            return;
        }
        self.codex.settings.model = slug.clone();
        self.codex.touched.insert("model");
        // The effort follows the model to its own default level, or to none
        // where the list names none, unless a settings file named one or it
        // was picked by hand.
        let from_file = self.codex.origins.get("effort").is_some_and(|s| s != &choice::codex_source("codex"));
        if !from_file && !self.codex.touched.contains("effort") {
            let own = self.codex_models.iter().flatten().find(|m| Some(&m.slug) == slug.as_ref()).and_then(|m| m.default_effort.clone());
            self.codex.settings.effort = own.unwrap_or_default();
        }
        cx.notify();
    }

    pub fn pick_effort(&mut self, effort: &str, cx: &mut Context<Self>) {
        match self.provider() {
            Provider::Claude => {
                self.claude.settings.effort = effort.to_owned();
                self.claude.touched.insert("effort");
                self.settle_claude();
            }
            Provider::Codex => {
                self.codex.settings.effort = effort.to_owned();
                self.codex.touched.insert("effort");
            }
        }
        cx.notify();
    }

    pub fn pick_perm(&mut self, perm: &str, cx: &mut Context<Self>) {
        self.claude.settings.perm = perm.to_owned();
        self.claude.touched.insert("perm");
        cx.notify();
    }

    pub fn pick_approval(&mut self, approval: &str, cx: &mut Context<Self>) {
        if self.codex_sandbox_unavailable && approval == "auto-review" {
            return;
        }
        let d = &mut self.codex;
        let was_auto = d.settings.approval == "auto-review";
        d.settings.approval = approval.to_owned();
        d.touched.insert("approval");
        // `--approve-for-me` brings its own sandbox; leaving it gives back
        // the one it took, so a change of approval alone changes no sandbox.
        if approval == "auto-review" && !was_auto {
            self.sandbox_before_auto = Some(d.touched.contains("sandbox").then(|| d.settings.sandbox.clone()));
            d.settings.sandbox = AUTO_REVIEW_SANDBOX.to_owned();
            d.touched.insert("sandbox");
        } else if approval != "auto-review" && was_auto {
            match self.sandbox_before_auto.take().flatten() {
                Some(picked) => d.settings.sandbox = picked,
                None => {
                    d.settings.sandbox =
                        if d.resolved.approval == "auto-review" { choice::CODEX_OWN.to_owned() } else { d.resolved.sandbox.clone() };
                    d.touched.remove("sandbox");
                }
            }
        }
        cx.notify();
    }

    pub fn pick_sandbox(&mut self, sandbox: &str, cx: &mut Context<Self>) {
        if self.codex_sandbox_unavailable {
            if choice::sandboxed_choice(sandbox) {
                return;
            }
            if self.codex.settings.approval == "auto-review" {
                self.pick_approval("on-request", cx);
            }
        }
        if self.codex.settings.approval != "auto-review" {
            self.codex.settings.sandbox = sandbox.to_owned();
            self.codex.touched.insert("sandbox");
            cx.notify();
        }
    }

    /// "back to …" under a control: the value the files gave, no longer the
    /// person's. The modes go back together, as `auto-review` moves both.
    pub fn revert(&mut self, field: &'static str, cx: &mut Context<Self>) {
        match self.provider() {
            Provider::Claude => {
                let r = self.claude.resolved.clone();
                let d = &mut self.claude;
                match field {
                    "model" => d.settings.model = r.model,
                    "effort" => d.settings.effort = r.effort,
                    _ => d.settings.perm = r.perm,
                }
                d.touched.remove(field);
                self.settle_claude();
            }
            Provider::Codex => {
                let r = self.codex.resolved.clone();
                let d = &mut self.codex;
                match field {
                    "model" => d.settings.model = r.model,
                    "effort" => d.settings.effort = r.effort,
                    _ => {
                        d.settings.approval = r.approval;
                        d.settings.sandbox = r.sandbox;
                        d.touched.remove("sandbox");
                        self.sandbox_before_auto = None;
                    }
                }
                d.touched.remove(field);
            }
        }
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

    /// The boxes differ from how they start in this folder. A worktree box
    /// not shown (the folder is not in git) is no flip.
    fn flipped(&self, cx: &gpui::App) -> bool {
        let (worktree, tools) = self.folder_start(cx);
        self.tools != tools || (self.worktree_shown() && self.worktree != worktree)
    }

    /// "back to …" beside the boxes: as the folder starts.
    pub fn boxes_back(&mut self, cx: &mut Context<Self>) {
        (self.worktree, self.tools) = self.folder_start(cx);
        cx.notify();
    }

    /// "keep for this folder": the boxes as they are become the folder's
    /// start. A worktree box not shown keeps what the folder's start says of
    /// it (`Workspace::keep_start` drops a start that is Settings' anyway).
    pub fn keep_for_folder(&mut self, cx: &mut Context<Self>) {
        let worktree = if self.worktree_shown() { self.worktree } else { self.folder_start(cx).0 };
        let (folder, tools) = (self.folder.clone(), self.tools);
        self.models.workspace.update(cx, |w, cx| w.keep_start(&folder, FolderStart { worktree, tools }, cx));
        cx.notify();
    }

    pub fn tick_trust(&mut self, cx: &mut Context<Self>) {
        self.ticked = (!self.trust_it()).then(|| (self.key(), self.trust_project().cloned(), self.origin.clone()));
        if self.codex_sandbox_unavailable && self.provider() == Provider::Codex {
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

    pub fn can_create(&self) -> bool {
        self.stage == Stage::Ready
            && self.origin.ensure_current().is_ok()
            && !self.folder.is_empty()
            && self.account.is_some()
            && self.trusted().is_some()
            && !self.trust_needed()
            && self.check().is_some_and(|c| c.refusal.is_none())
            && self.settings_ready()
            && !(self.codex_sandbox_unavailable
                && self.provider() == Provider::Codex
                && choice::codex_sandbox_blocked(&self.codex.settings, self.codex_own_sandbox))
            && !self.creating
            && self.list_wait.is_none()
    }

    fn settings(&self) -> Settings {
        match self.provider() {
            Provider::Claude => Settings::Claude(self.claude.settings.clone()),
            Provider::Codex => Settings::Codex(self.codex.settings.clone()),
        }
    }

    fn uses_default_mode(&self) -> bool {
        match self.provider() {
            Provider::Claude => !self.claude.touched.contains("perm"),
            Provider::Codex => !self.codex.touched.contains("approval") && !self.codex.touched.contains("sandbox"),
        }
    }

    /// Esc: the open list goes first; nothing closes while a chat is made.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu.take().is_some() {
            cx.notify();
            return false;
        }
        !self.creating
    }

    /// Enter: with a list open, it closes the list, as Esc does, and makes
    /// nothing: what the list shows is not chosen yet.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        self.create(window, cx);
    }

    pub fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_create() || !self.connected(cx) {
            return;
        }
        let Some(account) = self.account.clone() else { return };
        let mut make = Make::new(&self.folder, account, self.settings());
        make.default_mode = self.uses_default_mode();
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

/// The effort the core gives each model, that of the files' own model with
/// them where the account's list does not carry it.
fn by_model_of(dto: ClaudeDefaults) -> HashMap<String, Setting> {
    let mut by_model = dto.effort_by_model;
    if let (Some(model), Some(effort)) = (dto.model, dto.effort) {
        by_model.entry(model.value).or_insert(effort);
    }
    by_model
}

/// The files' answer for an account in a folder, and the account's models.
async fn resolve(host: &Attachment, account: &Account, folder: &str, trust: Option<&ProjectTrust>) -> Resolved {
    let mut args = json!({ "accountPath": account.path, "folder": folder });
    match account.provider {
        Provider::Claude => {
            let dto = ask::<ClaudeDefaults>(host, cmd::CLAUDE_DEFAULTS, args).await.ok();
            let (values, origins) = choice::claude_settings(dto.as_ref());
            let by_model = dto.map(by_model_of).unwrap_or_default();
            Resolved { claude: Some((values, origins, by_model)), codex: None }
        }
        Provider::Codex => {
            if let Some(trust) = trust {
                args["trustFolder"] = json!(trust);
            }
            let dto = ask::<CodexDefaults>(host, cmd::CODEX_DEFAULTS, args).await.ok();
            let (values, origins) = choice::codex_settings(dto.as_ref());
            Resolved { claude: None, codex: Some((values, origins, dto.map(|d| d.own_sandbox).unwrap_or_default())) }
        }
    }
}

/// The account's models: asked of the CLI where its catalog does not say,
/// which takes seconds, so the dialog is usable on the four aliases meanwhile.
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

impl Render for NewChat {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let tips = crate::kit::tips_on(window);
        let close = self.act(cx, |v, window, cx| {
            if v.may_close(cx) {
                v.close(window, cx);
            }
        });
        let provider = self.provider();
        let mut body = div().flex().flex_col().gap(u(8.)).p(u(8.)).children(self.targets(&p, tips, cx));
        let ready = self.stage == Stage::Ready && self.connected(cx);
        if ready {
            if self.browser.is_none() {
                body = body.child(ui::note(
                    &p,
                    match provider {
                        Provider::Claude => "Opens on this account's Claude Code settings; anything changed here applies to this chat only",
                        Provider::Codex if self.codex_sandbox_unavailable => {
                            "Docker blocks Codex sandboxes here. Only danger-full-access can run."
                        }
                        Provider::Codex => "Opens on this account's Codex config.toml; anything changed here applies to this chat only",
                    },
                ));
            }
            body = body.child(self.folders(&p, ui::tips_on(window), cx)).child(self.account_row(&p, cx));
            if !self.folder.is_empty() {
                body = match provider {
                    Provider::Claude => body.child(self.claude_fields(&p, tips, cx)),
                    Provider::Codex => body.child(self.codex_fields(&p, tips, cx)),
                };
            }
        } else {
            body = body.child(self.progress(&p, cx));
        }
        let can = ready && self.can_create();
        let foot = div()
            .flex()
            .flex_none()
            .justify_end()
            .items_center()
            .gap(u(6.))
            .p(u(8.))
            .when(ready && self.folder.is_empty(), |d| {
                d.child(div().flex_1().child(ui::note(&p, "Choose a folder")).selector(|| "newchat-choose-folder".into()))
            })
            .child(ui::button("newchat-cancel", &p, "Cancel", !self.creating, close.clone()))
            .child(ui::primary(
                "newchat-create",
                &p,
                if self.creating { "Creating..." } else { "Create" },
                can,
                self.act(cx, |v, window, cx| v.create(window, cx)),
            ));
        let scroll = ui::scroll("newchat-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "newchat",
            "New chat",
            u(520.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(foot),
        )
    }
}

impl NewChat {
    fn folders(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let selected = (!self.folder.is_empty()).then_some(self.folder.as_str());
        let mut offered = self.models.workspace.read(cx).offered_folders(selected, self.also.as_deref()).peekable();
        let paths = self.models.host.session_paths();
        let mut list = div().flex().flex_col().max_h(u(132.)).bg(p.well).py(u(2.)).rounded(u(ui::R_WELL)).shadow(ui::sunk(p));
        if offered.peek().is_none() {
            list = list.child(div().px(u(6.)).py(u(4.)).text_color(p.text_dim).child("Nothing here yet: browse for a folder."));
        }
        for (i, path) in offered.enumerate() {
            let on = paths.same(path, &self.folder);
            let (parent, leaf) = tail2(paths, path);
            let label = if paths.is_guest() {
                paths.display(path).into_owned()
            } else if parent.is_empty() {
                leaf
            } else {
                format!("{parent} / {leaf}")
            };
            let (pick, forget) = (path.to_owned(), path.to_owned());
            let id = format!("newchat-folder-{i}");
            let sel = id.clone();
            let x_id = format!("{id}-x");
            let x_sel = x_id.clone();
            let this = cx.weak_entity();
            let this_x = cx.weak_entity();
            list = list.child(
                ui::list::row(p, on)
                    .id(SharedString::from(id))
                    .selector(move || sel.clone())
                    .tip(tips, p, vec![paths.full_display(path).into_owned().into()])
                    .on_click(move |_, _, cx| {
                        let _ = this.update(cx, |v, cx| {
                            v.folder_picked = true;
                            v.choose_folder(&pick, cx);
                        });
                    })
                    .child(div().flex_1().min_w_0().truncate().when(paths.is_guest(), |d| d.text_ellipsis_start()).child(label))
                    .child(
                        div()
                            .id(SharedString::from(x_id))
                            .selector(move || x_sel.clone())
                            .flex_none()
                            .px(u(4.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = this_x.update(cx, |v, cx| v.forget(&forget, cx));
                            })
                            .child("×"),
                    ),
            );
        }
        let browse = div().flex().items_center().child(ui::button(
            "newchat-browse",
            p,
            if self.browser.is_some() { "Close browser" } else { "Browse..." },
            true,
            self.act(cx, Self::pick_folder),
        ));
        let mut section = div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(div().font_weight(gpui::FontWeight::BOLD).child("Folder"))
            .child(ui::scroll("newchat-folders", p, list))
            .child(browse)
            .children(self.browser.as_ref().map(|(browser, _)| browser.clone()));
        if let (Some(account), false, Some(false)) = (&self.account, self.folder.is_empty(), self.trusted())
            && (account.provider == Provider::Claude || self.trust_project().is_some())
        {
            let ticked = self.trust_it();
            let (label, note) = match account.provider {
                Provider::Claude => (
                    format!("Trust this folder for this account (\"{}\")", account.name),
                    "Claude Code remembers this choice for the account. Leave it unchecked to decide in the chat.",
                ),
                Provider::Codex => (
                    "Trust this project for this chat".into(),
                    "Luna remembers this choice until the chat is deleted. Leave it unchecked to decide in Codex.",
                ),
            };
            let mut trust = div()
                .flex()
                .flex_col()
                .gap(u(3.))
                .p(u(6.))
                .rounded(u(ui::R_WELL))
                .border_1()
                .border_color(p.attention)
                .child(ui::check("newchat-trust", p, label, ticked, true, self.act(cx, |v, _, cx| v.tick_trust(cx))))
                .child(ui::note(p, note));
            if let Some(project) = self.trust_project().filter(|project| !paths.same(&project.key, &self.folder)) {
                trust =
                    trust.child(ui::note(p, format!("Project folder: {}", paths.display(&project.key))).id("newchat-trust-project").tip(
                        tips && paths.is_guest(),
                        p,
                        vec![paths.full_display(&project.key).into_owned().into()],
                    ));
            }
            if self.trust_needed() {
                trust = trust
                    .child(div().child("Claude Code cannot ask about trust in a worktree it makes: tick this, or turn Git worktree off."));
            }
            section = section.child(trust);
        }
        if let Some(why) = self.check().and_then(|c| c.refusal.as_ref()) {
            section = section.child(
                ui::alert(p, Tone::Trouble, paths.display_message(why).into_owned())
                    .id("newchat-refusal")
                    .selector(|| "newchat-refusal".into())
                    .tip(tips && paths.is_guest(), p, vec![paths.full_display(why).into_owned().into()]),
            );
        }
        if let Some(why) = &self.list_wait {
            section = section.child(ui::alert(p, Tone::Working, why.clone()).id("newchat-loading").selector(|| "newchat-loading".into()));
        }
        if let Some(e) = &self.error {
            section = section.child(
                ui::alert(p, Tone::Trouble, format!("Could not create the chat: {}", paths.display_message(e)))
                    .id("newchat-error")
                    .selector(|| "newchat-error".into())
                    .tip(tips && paths.is_guest(), p, vec![paths.full_display(e).into_owned().into()]),
            );
        }
        section
    }

    /// An account as the picker names it, marked where it is signed out
    /// (a chat on it opens on the CLI's own sign-in), as the status bar
    /// knows it.
    pub(crate) fn account_label(&self, a: &Account, cx: &gpui::App) -> String {
        let out = if self.models.status.read(cx).signed_out(a.provider, &a.name) { " · signed out" } else { "" };
        format!("{} · {}{out}", provider_label(a.provider), a.name)
    }

    fn account_row(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let accounts: Vec<Account> = self.models.workspace.read(cx).accounts().map(<[Account]>::to_vec).unwrap_or_default();
        let face = match &self.account {
            Some(a) => self.account_label(a, cx),
            None if accounts.is_empty() => "no accounts".to_owned(),
            None => "choose an account".to_owned(),
        };
        let items = accounts
            .iter()
            .map(|a| {
                let chosen = self.account.as_ref() == Some(a);
                let a = a.clone();
                DropItem {
                    label: self.account_label(&a, cx).into(),
                    chosen,
                    enabled: true,
                    group: None,
                    pick: self.act(cx, move |v, _, cx| v.choose_account(a.clone(), cx)),
                }
            })
            .collect();
        let account = self.dropdown(p, cx, "account", face, items, u(220.), true);
        let row = div()
            .flex()
            .gap(u(16.))
            .child(div().flex().flex_col().gap(u(4.)).child(div().font_weight(gpui::FontWeight::BOLD).child("Account")).child(account));
        if self.folder.is_empty() {
            return row;
        }
        let mut isolation = div().flex().flex_col().gap(u(2.));
        if self.worktree_shown() {
            isolation = isolation.child(ui::check(
                "newchat-worktree",
                p,
                "Git worktree",
                self.worktree,
                true,
                self.act(cx, |v, _, cx| {
                    v.worktree = !v.worktree;
                    cx.notify();
                }),
            ));
        }
        isolation = isolation.child(ui::check(
            "newchat-tools",
            p,
            "Luna tools",
            self.tools,
            true,
            self.act(cx, |v, _, cx| {
                v.tools = !v.tools;
                cx.notify();
            }),
        ));
        let row = row
            .child(div().flex().flex_col().gap(u(4.)).child(div().font_weight(gpui::FontWeight::BOLD).child("Isolation")).child(isolation));
        // Where the boxes stand against the folder's start, and the ways
        // back and forward.
        let kept = self.kept_here(cx);
        let said = if !self.flipped(cx) {
            div().child(if kept { "as kept for this folder" } else { "as set in Settings" })
        } else {
            div()
                .flex()
                .gap(u(4.))
                .child("just for this chat:")
                .child(link(
                    "newchat-boxes-back",
                    p,
                    if kept { "back to this folder's start" } else { "back to the default" },
                    self.act(cx, |v, _, cx| v.boxes_back(cx)),
                ))
                .child("·")
                .child(link("newchat-boxes-keep", p, "keep for this folder", self.act(cx, |v, _, cx| v.keep_for_folder(cx))))
        };
        div().flex().flex_col().gap(u(2.)).child(row).child(div().flex().justify_end().text_color(p.text_dim).text_size(u(11.)).child(said))
    }

    #[allow(clippy::too_many_arguments)]
    fn dropdown(
        &self,
        p: &Palette,
        cx: &Context<Self>,
        id: &'static str,
        face: String,
        items: Vec<DropItem>,
        width: gpui::Pixels,
        enabled: bool,
    ) -> gpui::Stateful<Div> {
        Dropdown {
            id: format!("newchat-{id}"),
            face: face.into(),
            open: self.menu == Some(id),
            enabled,
            width,
            items,
            on_toggle: self.act(cx, move |v, _, cx| {
                v.menu = if v.menu == Some(id) { None } else { Some(id) };
                cx.notify();
            }),
            on_close: self.act(cx, move |v, _, cx| {
                if v.menu == Some(id) {
                    v.menu = None;
                    cx.notify();
                }
            }),
        }
        .render(p)
    }

    fn origin(&self, p: &Palette, cx: &Context<Self>, field: &'static str) -> Option<Div> {
        let (origins, changed) = match self.provider() {
            Provider::Claude => {
                let (s, r) = (&self.claude.settings, &self.claude.resolved);
                (
                    &self.claude.origins,
                    match field {
                        "model" => s.model != r.model,
                        "effort" => s.effort != r.effort,
                        _ => !self.uses_default_mode(),
                    },
                )
            }
            Provider::Codex => {
                let (s, r) = (&self.codex.settings, &self.codex.resolved);
                (
                    &self.codex.origins,
                    match field {
                        "model" => s.model != r.model,
                        "effort" => s.effort != r.effort,
                        // One line under both modes.
                        _ => !self.uses_default_mode(),
                    },
                )
            }
        };
        if changed {
            let back = format!("back to {}", self.describe_resolved(field));
            let id = format!("newchat-back-{field}");
            return Some(div().flex().gap(u(4.)).text_size(u(11.)).text_color(p.text_dim).child("just for this chat:").child(link(
                &id,
                p,
                back,
                self.act(cx, move |v, _, cx| v.revert(field, cx)),
            )));
        }
        let said = match origins.get(field) {
            Some(src) => format!("from {src}"),
            None if field == "effort" => format!("{} picks the level: Luna passes none", provider_label(self.provider())),
            None => "nothing in settings says: Luna's own default".to_owned(),
        };
        Some(ui::note(p, said).text_size(u(11.)))
    }

    /// What a field goes back to, as its control shows it.
    fn describe_resolved(&self, field: &str) -> String {
        match self.provider() {
            Provider::Claude => {
                let r = &self.claude.resolved;
                match field {
                    "model" => r.model.clone(),
                    "effort" if r.effort.is_empty() => choice::CLAUDE_OWN_LABEL.to_owned(),
                    "effort" => r.effort.clone(),
                    _ if r.perm.is_empty() => choice::CLAUDE_OWN_LABEL.to_owned(),
                    _ => r.perm.clone(),
                }
            }
            Provider::Codex => {
                let r = &self.codex.resolved;
                match field {
                    "model" => match &r.model {
                        Some(slug) => {
                            self.codex_models.iter().flatten().find(|m| &m.slug == slug).map_or(slug.clone(), |m| m.display_name.clone())
                        }
                        None => "Codex's default model".to_owned(),
                    },
                    "effort" if r.effort.is_empty() => codex_mode_label(choice::CODEX_OWN).to_owned(),
                    "effort" => r.effort.clone(),
                    _ => format!("{} / {}", codex_mode_label(&r.approval), codex_mode_label(&r.sandbox)),
                }
            }
        }
    }

    /// A model drop-down's lines (choice.rs `claude_model_entries`,
    /// `codex_model_entries`), each picking its value.
    fn model_items(&self, cx: &Context<Self>, entries: &[ModelEntry], chosen: impl Fn(&str) -> bool) -> Vec<DropItem> {
        let provider = self.provider();
        entries
            .iter()
            .map(|e| {
                let value = e.value.clone();
                DropItem {
                    label: e.label.clone().into(),
                    chosen: chosen(&e.value),
                    enabled: true,
                    group: e.group.map(SharedString::from),
                    pick: self.act(cx, move |v, _, cx| match provider {
                        Provider::Claude => v.pick_claude_model(&value, cx),
                        Provider::Codex => v.pick_codex_model(Some(value.clone()), cx),
                    }),
                }
            })
            .collect()
    }

    /// The model drop-down's lines for the account's CLI, the files' model
    /// marked as the default once they have answered for this account and
    /// folder: until then `resolved` may still be another account's.
    pub fn model_entries(&self) -> Vec<ModelEntry> {
        let ready = self.settings_ready();
        match self.provider() {
            Provider::Claude => {
                let resolved = ready.then_some(self.claude.resolved.model.as_str());
                choice::claude_model_entries(&self.claude_list(), &self.claude.settings.model, resolved)
            }
            Provider::Codex => choice::codex_model_entries(
                self.codex_models.as_deref().unwrap_or_default(),
                self.codex.settings.model.as_deref(),
                self.codex.resolved.model.as_deref().filter(|_| ready),
            ),
        }
    }

    /// The hint each of the chosen model's levels carries, as the CLI's model
    /// list gives it: none for a model the list does not know.
    pub fn effort_hints(&self) -> HashMap<String, String> {
        match self.provider() {
            Provider::Claude => self.listed_claude().map(|m| m.effort_hints).unwrap_or_default(),
            Provider::Codex => {
                let model = self.codex.settings.model.as_ref();
                self.codex_models.iter().flatten().find(|m| Some(&m.slug) == model).map(|m| m.effort_hints.clone()).unwrap_or_default()
            }
        }
    }

    fn claude_fields(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let s = &self.claude.settings;
        let listed = self.listed_claude();
        let entries = self.model_entries();
        let face = entries.iter().find(|e| e.value == s.model).map_or_else(|| s.model.clone(), |e| e.label.clone());
        let items = self.model_items(cx, &entries, |v| v == s.model);
        let model = self.dropdown(p, cx, "model", face, items, u(260.), true);
        let mut efforts = choice::efforts_for(&s.model, listed.as_ref());
        // One picked on another model stays, on one that takes none too: it is
        // what goes, and what can be put back.
        if !s.effort.is_empty() && !efforts.contains(&s.effort) {
            efforts.push(s.effort.clone());
        }
        let effort: AnyElement = if efforts.is_empty() {
            ui::note(p, format!("{} takes no effort level.", listed.as_ref().map_or(s.model.as_str(), |m| m.display_name.as_str())))
                .into_any_element()
        } else {
            self.efforts(p, tips, cx, &efforts, &s.effort)
        };
        let mut perms = div().flex().flex_col().gap(u(3.));
        for (perm, hint) in PERMS {
            perms = perms.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(ui::radio(
                        &format!("newchat-perm-{perm}"),
                        p,
                        perm,
                        s.perm == perm,
                        true,
                        self.act(cx, move |v, _, cx| v.pick_perm(perm, cx)),
                    ))
                    .child(ui::note(p, hint)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(self.field(p, cx, "Model", model.into_any_element(), "model"))
            .child(self.field(p, cx, "Effort", effort, if efforts.is_empty() { "" } else { "effort" }))
            .child(self.field(p, cx, "Permission mode", perms.into_any_element(), "perm"))
    }

    fn codex_fields(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let s = &self.codex.settings;
        let list = self.codex_models.clone().unwrap_or_default();
        let listed = list.iter().find(|m| Some(&m.slug) == s.model.as_ref());
        let entries = self.model_entries();
        let items = self.model_items(cx, &entries, |v| Some(v) == s.model.as_deref());
        let model: AnyElement = if items.is_empty() {
            ui::note(
                p,
                if self.codex_models.is_none() {
                    "Asking Codex for its models..."
                } else {
                    "Codex gave no model list: the chat runs on its default model."
                },
            )
            .into_any_element()
        } else {
            let face = entries
                .iter()
                .find(|e| Some(e.value.as_str()) == s.model.as_deref())
                .map_or_else(|| list[0].display_name.clone(), |e| e.label.clone());
            self.dropdown(p, cx, "model", face, items, u(260.), true).into_any_element()
        };
        let mut efforts: Vec<String> = match listed {
            Some(m) if !m.efforts.is_empty() => m.efforts.clone(),
            _ => CODEX_EFFORTS.iter().map(|e| (*e).to_owned()).collect(),
        };
        if !s.effort.is_empty() && !efforts.contains(&s.effort) {
            efforts.push(s.effort.clone());
        }
        let auto = s.approval == "auto-review";
        let unavailable = self.codex_sandbox_unavailable;
        let mut approvals = div().flex().flex_col().gap(u(3.));
        for a in CODEX_APPROVALS {
            approvals = approvals.child(ui::radio(
                &format!("newchat-approval-{a}"),
                p,
                codex_mode_label(a),
                s.approval == a,
                !(unavailable && a == "auto-review"),
                self.act(cx, move |v, _, cx| v.pick_approval(a, cx)),
            ));
        }
        let mut sandboxes = div().flex().flex_col().gap(u(3.));
        for sb in CODEX_SANDBOXES {
            let label = if unavailable && sb == choice::CODEX_OWN {
                let outcome = if self.settings_ready() { self.codex_own_sandbox } else { CodexOwnSandbox::Unknown };
                match outcome {
                    CodexOwnSandbox::FullAccess => "Codex's own (full access)",
                    CodexOwnSandbox::Sandboxed => "Codex's own (sandboxed)",
                    CodexOwnSandbox::Unknown => "Codex's own (unknown)",
                }
            } else {
                codex_mode_label(sb)
            };
            sandboxes = sandboxes.child(ui::radio(
                &format!("newchat-sandbox-{sb}"),
                p,
                label,
                s.sandbox == sb,
                if unavailable { !choice::sandboxed_choice(sb) } else { !auto },
                self.act(cx, move |v, _, cx| v.pick_sandbox(sb, cx)),
            ));
        }
        let modes = div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(div().flex().gap(u(24.)).child(approvals).child(sandboxes))
            .when(!unavailable, |modes| modes.child(ui::note(p, choice::codex_mode_hint(&s.approval, &s.sandbox))));
        div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(self.field(p, cx, "Model", model, "model"))
            .child(self.field(p, cx, "Reasoning effort", self.efforts(p, tips, cx, &efforts, &s.effort), "effort"))
            .child(self.field(p, cx, "Approval & sandbox", modes.into_any_element(), "approval"))
    }

    /// The levels side by side, each with its hint as a tooltip.
    fn efforts(&self, p: &Palette, tips: bool, cx: &Context<Self>, levels: &[String], current: &str) -> AnyElement {
        let mut hints = self.effort_hints();
        ui::segmented_tipped(
            "newchat-effort",
            p,
            levels
                .iter()
                .map(|e| {
                    let level = e.clone();
                    let hint = hints.remove(e).map(SharedString::from);
                    (SharedString::from(e.clone()), e == current, self.act(cx, move |v, _, cx| v.pick_effort(&level, cx)), hint)
                })
                .collect(),
            true,
            tips,
        )
        .into_any_element()
    }

    fn field(&self, p: &Palette, cx: &Context<Self>, label: &'static str, control: AnyElement, origin: &'static str) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .child(div().font_weight(gpui::FontWeight::BOLD).child(label))
            .child(control)
            .children(if origin.is_empty() { None } else { self.origin(p, cx, origin) })
    }
}

/// A word to click in a line of notes: "back to …", "keep for this folder".
fn link(id: &str, p: &Palette, label: impl Into<SharedString>, on_click: OnClick) -> gpui::Stateful<Div> {
    let selector = id.to_owned();
    div()
        .id(SharedString::from(id.to_owned()))
        .selector(move || selector.clone())
        .text_color(p.text)
        .font_weight(gpui::FontWeight::BOLD)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx)
        })
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_by_its_last_two_parts() {
        use crate::SessionPaths;
        assert_eq!(tail2(SessionPaths::ThisPc, "E:\\Projects\\luna\\"), ("Projects".into(), "luna".into()));
        assert_eq!(tail2(SessionPaths::ThisPc, "/home/me/repo"), ("me".into(), "repo".into()));
        assert_eq!(tail2(SessionPaths::ThisPc, "repo"), (String::new(), "repo".into()));
        assert_eq!(tail2(SessionPaths::GuestLinux(1), r"/work/Foo\Bar"), ("work".into(), r"Foo\Bar".into()));
    }
}
