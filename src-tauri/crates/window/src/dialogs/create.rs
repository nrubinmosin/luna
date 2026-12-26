//! Making a chat, in one place: the new-chat dialog, the quick chat, a
//! helper opened as a chat and an orphan adopted all come through here, so
//! they cannot drift on trust, naming or placement
//! (src/features/new-chat/create.ts). A folder the chat could not start in
//! is refused before anything is written for it;
//! Luna creates no worktree, the CLI makes its own from the flag the chat
//! keeps.

use super::choice::{ClaudeSettings, CodexDefaults, CodexSettings, Settings, codex_sandbox_blocked};
use super::cmd;
use crate::dto::{ClaudeTrust, CodexFolderTrust, ProjectTrust};
use crate::host::Attachment;
use crate::models::Models;
use crate::panels::ask;
use crate::state::{Chat, Folder, NameSource, Placed, Status};
use crate::status::dto::Orphan;
use crate::term::paste::Provider;
use crate::workspace::{Account, Workspace, claude_worktree_folder, is_worktree, new_id};
use gpui::{App, AsyncApp, Context};
use serde::Deserialize;
use serde_json::json;

/// `chat_folder_check`'s answer (pty/folder.rs `FolderCheck`): what keeps a
/// chat from starting in a folder, and whether the folder is in git, the
/// only place a worktree is offered.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct FolderCheck {
    pub refusal: Option<String>,
    pub in_git: bool,
    pub unavailable: bool,
}

/// The provider as the host's commands name it.
pub fn key(p: Provider) -> &'static str {
    match p {
        Provider::Claude => "claude",
        Provider::Codex => "codex",
    }
}

pub fn trusted_cmd(p: Provider) -> &'static str {
    match p {
        Provider::Claude => cmd::CLAUDE_FOLDER_TRUSTED,
        Provider::Codex => cmd::CODEX_FOLDER_TRUSTED,
    }
}

/// Whether the account has accepted the CLI's trust prompt for the folder;
/// true when it cannot be told.
pub(crate) async fn folder_trusted(host: &Attachment, p: Provider, account: &str, folder: &str) -> Result<bool, String> {
    Ok(folder_trust(host, p, account, folder).await?.trusted())
}

/// Whether the CLI trusts the folder a chat would start in, and by what.
#[derive(Clone, Debug)]
pub(crate) enum FolderTrust {
    Claude(ClaudeTrust),
    Codex(CodexFolderTrust),
    /// No folder or account to ask about, or no answer to go by: the chat
    /// starts and the CLI asks what it asks.
    Open,
}

impl FolderTrust {
    pub fn trusted(&self) -> bool {
        match self {
            FolderTrust::Claude(trust) => trust.trusted(),
            FolderTrust::Codex(trust) => trust.trusted,
            FolderTrust::Open => true,
        }
    }

    pub fn project(&self) -> Option<&ProjectTrust> {
        match self {
            FolderTrust::Codex(trust) => trust.project.as_ref(),
            _ => None,
        }
    }

    /// Luna cannot say whether the CLI would ask.
    pub fn unknown(&self) -> bool {
        matches!(self, FolderTrust::Claude(ClaudeTrust::Unknown))
    }
}

pub(crate) async fn folder_trust(host: &Attachment, p: Provider, account: &str, folder: &str) -> Result<FolderTrust, String> {
    let args = json!({ "accountPath": account, "folder": folder });
    match p {
        Provider::Claude => {
            let answer: serde_json::Value = ask(host, trusted_cmd(p), args).await?;
            ClaudeTrust::read(&answer)
                .map(FolderTrust::Claude)
                .ok_or_else(|| "the core's answer about the folder's trust does not read".into())
        }
        Provider::Codex => ask(host, trusted_cmd(p), args).await.map(FolderTrust::Codex),
    }
}

/// What a chat is made from.
#[derive(Clone, Debug)]
pub struct Make {
    pub folder: String,
    pub account: Account,
    pub settings: Settings,
    pub worktree: bool,
    /// Luna's MCP tools attached.
    pub tools: bool,
    /// The person's choice to save Claude Code account trust.
    pub trust: bool,
    /// The Codex project shown and approved in the dialog.
    pub codex_trust: Option<ProjectTrust>,
    pub name: Option<String>,
    /// Where `name` is from: the person or, for a helper opened as a chat,
    /// the agent that named it; else its prompt.
    pub name_source: NameSource,
    /// A helper opened as a chat keeps the id its transcript and Luna's log
    /// know it by.
    pub id: Option<String>,
    /// A helper opened as a chat: never remembered as the person's last
    /// choice, and seated by the caller once the core has let go of it.
    pub from_helper: bool,
    /// An existing worktree of `folder` to run in: the helper's caller's.
    pub in_worktree: Option<String>,
    pub read_only: bool,
    pub agent: Option<String>,
    pub session_id: Option<String>,
}

impl Make {
    pub fn new(folder: &str, account: Account, settings: Settings) -> Make {
        Make {
            folder: folder.to_owned(),
            account,
            settings,
            worktree: false,
            tools: false,
            trust: false,
            codex_trust: None,
            name: None,
            name_source: NameSource::User,
            id: None,
            from_helper: false,
            in_worktree: None,
            read_only: false,
            agent: None,
            session_id: None,
        }
    }
}

/// What the start would refuse, and the trust the person ticked, written
/// before the session spawns. Nothing is written for a refused folder.
async fn prepare(host: &Attachment, make: &Make) -> Result<(), String> {
    let (p, account) = (make.account.provider, make.account.path.as_str());
    if !make.from_helper && !account.is_empty() {
        let worktree = make.worktree && make.in_worktree.is_none();
        let check: FolderCheck = ask(host, cmd::CHAT_FOLDER_CHECK, json!({ "folder": make.folder, "worktree": worktree })).await?;
        if let Some(why) = check.refusal {
            return Err(why);
        }
    }
    if p == Provider::Claude
        && make.trust
        && !make.from_helper
        && !account.is_empty()
        && !folder_trusted(host, p, account, &make.folder).await?
    {
        ask::<serde_json::Value>(host, cmd::CLAUDE_TRUST_FOLDER, json!({ "accountPath": account, "folder": make.folder })).await?;
    }
    Ok(())
}

/// The chat `make` describes, named `chat N` unless it has a name.
fn build(make: &Make, ws: &Workspace, cx: &App) -> Chat {
    let board = ws.boards(cx).board;
    let n = ws.state.chats().filter(|c| c.board == board).count() + 1;
    let name = make.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let mut chat = Chat {
        id: make.id.clone().unwrap_or_else(|| new_id("c", n)),
        name: name.map_or_else(|| format!("chat {n}"), str::to_owned),
        name_source: name.map(|_| make.name_source),
        status: Status::Resting,
        question_told: None,
        provider: make.account.provider,
        account: make.account.name.clone(),
        board,
        worktree: make.worktree,
        worktree_path: make.in_worktree.clone(),
        session_id: make.session_id.clone(),
        tools: make.tools,
        codex_trust: make.codex_trust.clone(),
        model: None,
        effort: String::new(),
        perm: None,
        approval: None,
        reviewer: None,
        sandbox: None,
        network: false,
        read_only: make.read_only,
        agent: make.agent.clone(),
        model_seen: None,
        adopt: None,
    };
    settle(&mut chat, make.settings.clone());
    chat
}

/// Gives `chat` its settings.
fn settle(chat: &mut Chat, settings: Settings) {
    match settings {
        Settings::Claude(ClaudeSettings { model, effort, perm }) => (chat.model, chat.effort, chat.perm) = (model, effort, perm),
        Settings::Codex(CodexSettings { model, effort, approval, reviewer, sandbox, network }) => {
            (chat.model, chat.effort) = (model, effort);
            (chat.approval, chat.reviewer) = (approval, reviewer);
            (chat.sandbox, chat.network) = (sandbox, network);
        }
    }
}

/// Makes the chat: the checks first, then listed and, for a person's own,
/// seated where it will be seen, and the folder and account remembered. A
/// helper opened as a chat is listed only (`Workspace::place_chat` seats it
/// once the core has let go). Errs with nothing written for a folder its
/// start would refuse, while the chat list has not come
/// (`Workspace::list_wait`) and while an update installs
/// (`Workspace::unfrozen`), asked as it starts and again as the chat is
/// listed: the list read after would replace a chat made before it.
pub(crate) async fn create(models: &Models, host: &Attachment, make: Make, cx: &mut AsyncApp) -> Result<String, String> {
    // Refused while the list has not come or an update installs, before
    // anything is asked of the host, and again once the checks are done.
    let ws = models.workspace.clone();
    if let Some(why) = cx.update(|cx| ws.read(cx).creation_wait(cx)) {
        return Err(why);
    }
    cx.update(|cx| ws.read(cx).unfrozen())?;
    prepare(host, &make).await?;
    cx.update(|cx| {
        ws.update(cx, |w, cx| {
            host.ensure_current()?;
            if let Some(why) = w.creation_wait(cx) {
                return Err(why);
            }
            w.unfrozen()?;
            let chat = build(&make, w, cx);
            let id = chat.id.clone();
            if make.from_helper {
                w.list_chat(&make.folder, chat, cx);
            } else {
                w.add_chat(&make.folder, chat, true, cx)?;
                w.remember_start(&make.folder, &make.account, cx);
                w.remember_chat_target(cx);
            }
            Ok(id)
        })
    })
}

impl Workspace {
    /// A chat listed but not seated: a helper opened as a chat, until the
    /// core has let go of it.
    pub fn list_chat(&mut self, folder: &str, chat: Chat, cx: &mut Context<Self>) {
        if self.frozen() {
            return log::warn!("chat {} not listed: {}", chat.id, crate::workspace::FROZEN);
        }
        let n = self.state.folders.len();
        self.state.add_chat(folder, chat, false, || new_id("f", n));
        self.changed(cx);
    }

    /// A chat for a session no chat reaches (the orphan line's Adopt, once the
    /// core has said it still runs), listed and seated where it will be seen.
    /// It takes the session's own id, so its pane's start finds the process
    /// running and attaches to it, its scrollback with it, and launches
    /// nothing (pty/spawn.rs `spawn`); its lifecycle record is the session's,
    /// by that id. The settings matter only if its CLI starts again (resuming
    /// the CLI's session where the scan found one): what the core's registry
    /// says it was started with, its Luna tools included; where it says
    /// nothing, no model or effort and the most guarded modes (`default`;
    /// `on-request`, `read-only`), as a session left to its CLI's settings
    /// may have run more guarded than they are now. On
    /// the account Luna lists at the path it runs on, into the folder a
    /// Claude Code worktree was made in, else the one it runs in, and onto
    /// the board on screen. A Codex worktree's folder, under the account's
    /// own, is not offered to the new-chat dialog.
    pub fn adopt_orphan(&mut self, o: &Orphan, cx: &mut Context<Self>) -> Result<Placed, String> {
        let provider = o.provider.ok_or("The session's provider is unknown.")?;
        let account = self.orphan_account(o).ok_or("The account is no longer listed.")?.name.clone();
        let paths = self.state.session_paths;
        let project = (provider == Provider::Claude).then(|| claude_worktree_folder(paths, &o.cwd)).flatten();
        let folder = project.clone().unwrap_or_else(|| o.cwd.clone());
        let codex_worktree = provider == Provider::Codex && is_worktree(paths, provider, &o.cwd);
        let title = o.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
        let in_worktree = project.is_some() || codex_worktree;
        let modes = o.modes.clone();
        let known = modes.clone().unwrap_or_default();
        let mut chat = Chat {
            id: o.id.clone(),
            name: title.map_or_else(
                || format!("recovered session {}", o.id.chars().skip(o.id.chars().count().saturating_sub(4)).collect::<String>()),
                |t| t.chars().take(80).collect(),
            ),
            name_source: title.map(|_| NameSource::Prompt),
            status: Status::Resting,
            question_told: None,
            provider,
            account,
            board: self.boards(cx).board,
            worktree: in_worktree,
            worktree_path: in_worktree.then(|| o.cwd.clone()),
            session_id: o.session_id.clone(),
            tools: known.tools,
            codex_trust: None,
            model: None,
            effort: String::new(),
            perm: None,
            approval: None,
            reviewer: None,
            sandbox: None,
            network: false,
            read_only: known.read_only,
            agent: known.agent.clone(),
            model_seen: None,
            adopt: o.start.clone(),
        };
        let effort = known.effort.unwrap_or_default();
        let guarded = |mode: &str| modes.is_none().then(|| mode.to_owned());
        let settings = match provider {
            Provider::Claude => {
                Settings::Claude(ClaudeSettings { model: known.model, effort, perm: known.permission_mode.or_else(|| guarded("default")) })
            }
            Provider::Codex => Settings::Codex(CodexSettings {
                model: known.model,
                effort,
                approval: known.approval.or_else(|| guarded("on-request")),
                reviewer: known.approvals_reviewer,
                sandbox: known.sandbox.or_else(|| guarded("read-only")),
                network: known.network_enabled,
            }),
        };
        settle(&mut chat, settings);
        self.add_chat(&folder, chat, !codex_worktree, cx)
    }

    /// Where the last chat was made: folder and account have no settings
    /// file to come from, so they are remembered instead of asked again.
    pub fn remember_start(&mut self, folder: &str, account: &Account, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        self.state.new_chat.last_folder = Some(folder.to_owned());
        self.state.new_chat.last_account = Some(crate::state::AccountRef { provider: account.provider, name: account.name.clone() });
        self.changed(cx);
    }

    /// A folder looked for is one that will be looked for again: offered by
    /// the dialog from now on. The path as the list spells it: a folder
    /// saved already keeps its spelling.
    pub fn remember_folder(&mut self, path: &str, cx: &mut Context<Self>) -> String {
        if self.frozen() {
            return path.to_owned();
        }
        let saved = match self.state.folder_at_mut(path) {
            Some(f) => {
                f.picked = true;
                f.path.clone()
            }
            None => {
                let n = self.state.folders.len();
                self.state.folders.push(Folder {
                    id: new_id("f", n),
                    path: path.to_owned(),
                    open: true,
                    chats: Vec::new(),
                    picked: true,
                    start: None,
                });
                path.to_owned()
            }
        };
        self.changed(cx);
        saved
    }

    /// Forgets a folder and its folder history if it holds no chats.
    pub fn forget_folder(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if self.frozen() {
            return false;
        }
        let paths = self.state.session_paths;
        let at = self.state.folders.iter().position(|f| paths.same(&f.path, path));
        if let Some(at) = at {
            if !self.state.folders[at].chats.is_empty() {
                return false;
            }
            self.state.folders.remove(at);
        }
        let was_last = self.state.new_chat.last_folder.as_deref().is_some_and(|last| paths.same(last, path));
        if was_last {
            self.state.new_chat.last_folder = None;
        }
        if at.is_some() || was_last {
            self.changed(cx);
        }
        true
    }

    /// The dialog's "keep for this folder": `start` is how its boxes start
    /// in `folder` from now on. One that is Settings' anyway is no start of
    /// the folder's own, which follows Settings again.
    pub fn keep_start(&mut self, folder: &str, start: crate::state::FolderStart, cx: &mut Context<Self>) {
        if self.frozen() {
            return;
        }
        let d = self.new_chat_start();
        let own = (start.worktree != d.worktree || start.tools != d.tools).then_some(start);
        match self.state.folder_at_mut(folder) {
            Some(f) => f.start = own,
            None => {
                let n = self.state.folders.len();
                self.state.folders.push(Folder {
                    id: new_id("f", n),
                    path: folder.to_owned(),
                    open: true,
                    chats: Vec::new(),
                    picked: true,
                    start: own,
                });
            }
        }
        self.changed(cx);
    }

    /// How the dialog's boxes start in `folder`: its own start where one was
    /// kept, else the defaults from Settings. Nothing a chat is made with
    /// changes either.
    pub fn start_in(&self, folder: &str) -> (bool, bool) {
        match self.state.folder_at(folder).and_then(|f| f.start.as_ref()) {
            Some(s) => (s.worktree, s.tools),
            None => {
                let d = self.new_chat_start();
                (d.worktree, d.tools)
            }
        }
    }

    /// The chat on screen, whose folder and account quick chat takes.
    fn working_on(&self, cx: &App) -> Option<&Chat> {
        let focused = self.boards(cx).home_chat().filter(|p| self.place(p.id(), cx) == **p);
        let id = focused.map(|p| p.id()).or(self.state.active.as_deref())?;
        self.state.find(id)
    }

    /// The account a new chat opens on: `last`, the one the last chat was
    /// made on, while it is listed, else the first; None until the accounts
    /// are listed.
    pub fn new_chat_account(&self, last: Option<&crate::state::AccountRef>) -> Option<Account> {
        last.and_then(|a| self.account_named(a.provider, &a.name)).or_else(|| self.accounts().and_then(|a| a.first().cloned()))
    }

    /// The account of `provider` and `name`.
    pub fn account_named(&self, provider: Provider, name: &str) -> Option<Account> {
        self.accounts()?.iter().find(|a| a.provider == provider && a.name == name).cloned()
    }

    /// The folders a person launched in or browsed to, plus explicit paths
    /// that might not yet be in the catalog.
    pub fn offered_folders<'a>(&'a self, selected: Option<&'a str>, also: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        let paths = self.state.session_paths;
        let also = also.filter(|also| selected.is_none_or(|path| !paths.same(path, also)));
        selected.into_iter().chain(also).chain(self.state.folders.iter().filter_map(move |f| {
            let path = paths.expand(&f.path);
            (f.picked && !path.is_empty() && [selected, also].into_iter().flatten().all(|offered| !paths.same(offered, &path)))
                .then_some(f.path.as_str())
        }))
    }

    pub fn new_chat_folder(&self, explicit: Option<&str>) -> Option<String> {
        let path = explicit.filter(|p| !p.is_empty()).or_else(|| self.state.new_chat.last_folder.as_deref().filter(|p| !p.is_empty()));
        if let Some(path) = path {
            return Some(self.state.session_paths.expand(path).into_owned());
        }
        let mut offered = self.offered_folders(None, None);
        let only = offered.next()?;
        offered.next().is_none().then(|| self.state.session_paths.expand(only).into_owned())
    }
}

struct QuickStart {
    folder: String,
    account: Option<Account>,
    worktree: bool,
    tools: bool,
}

enum QuickError {
    FolderUnavailable(String),
    Refused(String),
}

/// Quick chat (Ctrl+Shift+N) takes the folder and account of the chat on
/// screen together. With no usable folder there it uses the dialog's defaults.
/// The dialog handles missing choices, trust and other refusals.
pub fn quick_chat(window: &mut gpui::Window, cx: &mut App) {
    let Some(models) = crate::focused_models(cx) else { return };
    if !models.host.attachment_current()
        || models.core.read(cx).link().state != crate::dto::LinkState::Up
        || models.workspace.read(cx).environment_start.pending()
        || models.workspace.read(cx).creation_wait(cx).is_some()
    {
        return super::new_chat_for(models, None, window, cx);
    }
    let handle = window.window_handle();
    let ws = models.workspace.read(cx);
    let paths = models.host.session_paths();
    let start = |folder: String, account| {
        let (worktree, tools) = ws.start_in(&folder);
        QuickStart { folder, account, worktree, tools }
    };
    let screen = ws.working_on(cx).and_then(|chat| {
        let folder = &ws.state.folder_of(&chat.id)?.path;
        (!folder.is_empty()).then(|| start(paths.expand(folder).into_owned(), ws.account_named(chat.provider, &chat.account)))
    });
    let mut fallback = ws.new_chat_folder(None).map(|folder| start(folder, ws.new_chat_account(ws.state.new_chat.last_account.as_ref())));
    let from_screen = screen.is_some();
    let Some(mut start) = screen.or_else(|| fallback.take()) else {
        return super::new_chat_for(models, None, window, cx);
    };
    let host = Attachment::capture(&models.host);
    cx.spawn(async move |cx| {
        let mut made = quick(&models, &host, &start, cx).await;
        let mut use_start = true;
        if from_screen && matches!(made, Err(QuickError::FolderUnavailable(_))) {
            if let Some(other) = fallback.filter(|other| !paths.same(&other.folder, &start.folder)) {
                start = other;
                made = quick(&models, &host, &start, cx).await;
            } else {
                use_start = false;
            }
        }
        if let Err(QuickError::FolderUnavailable(why) | QuickError::Refused(why)) = made
            && host.ensure_current().is_ok()
        {
            log::info!("quick chat: the dialog takes it from here: {why}");
            let QuickStart { folder, account, worktree, tools } = start;
            let account = account.filter(|_| why == crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE);
            let _ = handle.update(cx, |_, window, cx| {
                let dialog = super::new_chat_draft(models, use_start.then_some(folder), window, cx);
                if let (Some(dialog), Some(account)) = (dialog, account) {
                    dialog.update(cx, |v, cx| {
                        if v.account.as_ref() != Some(&account) {
                            v.choose_account(account, cx);
                        }
                        v.worktree = worktree;
                        v.tools = tools;
                        cx.notify();
                    });
                }
            });
        }
    })
    .detach();
}

async fn quick(models: &Models, host: &Attachment, start: &QuickStart, cx: &mut AsyncApp) -> Result<String, QuickError> {
    let folder = &start.folder;
    let check = ask::<FolderCheck>(host, cmd::CHAT_FOLDER_CHECK, json!({ "folder": folder, "worktree": false }))
        .await
        .map_err(QuickError::Refused)?;
    if let Some(why) = check.refusal {
        return Err(if check.unavailable { QuickError::FolderUnavailable(why) } else { QuickError::Refused(why) });
    }
    let account = start.account.clone().ok_or_else(|| QuickError::Refused("the account is not listed".into()))?;
    if !folder_trusted(host, account.provider, &account.path, folder).await.unwrap_or(false) {
        return Err(QuickError::Refused("the folder is not trusted in the account".into()));
    }
    // The saved start says worktree for every folder, but the dialog shows
    // that box only in git; a chat made without the dialog asks the same
    // question, and a folder outside git gets no worktree flag.
    if account.provider == Provider::Codex && cx.update(|cx| codex_sandbox_unavailable(models, cx)) {
        let own = ask::<CodexDefaults>(host, cmd::CODEX_DEFAULTS, json!({ "accountPath": account.path, "folder": folder })).await;
        if codex_sandbox_blocked(&CodexSettings::default(), own.map(|d| d.own_sandbox).unwrap_or_default()) {
            return Err(QuickError::Refused(crate::dto::CODEX_ENVIRONMENT_SANDBOX_UNAVAILABLE.into()));
        }
    }
    let settings = Settings::none(account.provider);
    let mut make = Make::new(folder, account, settings);
    make.worktree = start.worktree && check.in_git;
    make.tools = start.tools;
    create(models, host, make, cx).await.map_err(QuickError::Refused)
}

pub(super) fn codex_sandbox_unavailable(models: &Models, cx: &App) -> bool {
    models.host.session_paths().is_guest()
        && models.core.read(cx).link().core.as_ref().is_some_and(|core| core.codex_sandbox_available == Some(false))
}
