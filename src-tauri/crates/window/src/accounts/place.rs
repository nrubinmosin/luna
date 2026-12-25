//! The accounts of one place, This PC or an environment: what is read of
//! them, what each of the page's controls asks of that place's host, and the
//! windows an action opens over the panel. Each place has an entity of its
//! own, so even a late callback can only see its own models.

mod paste;
mod selectors;

use super::editor::ConfigEditor;
use super::login::{Closed, LoginWindow};
use super::view::Sel;
use super::{Account, AccountsRoot, Identity, Limits, SyncReport, SyncState};
use crate::account_copy;
use crate::account_hooks::FileHooks;
use crate::desktop::{Pick, PickKind};
use crate::dto::{ClaudeTrustedFolder, ClaudeWithout, LinkState};
use crate::host::{Answer, Attachment};
use crate::identity::Target;
use crate::kit::{self as ui, Button, Confirm, OnClick, Tone};
use crate::library::cap;
use crate::models::{Models, NewEpoch};
use crate::panels::{Provider, ask, cmd};
use crate::scale::u;
use crate::selector::Selector;
use crate::theme::Palette;
use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
};
use gpui_component::input::{InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// An account as `create_account` answers it: with its folder's identity.
#[derive(serde::Deserialize)]
struct Made {
    #[serde(flatten)]
    account: Account,
    id: String,
}

struct Rename {
    account: Account,
    field: Entity<InputState>,
    identity: Option<Identity>,
    scope: Attachment,
}

/// Copy now, asked about: the account copied, and those that lose their own.
#[derive(Clone)]
struct Copying {
    cli: Provider,
    from: Account,
    onto: Vec<Account>,
    scope: Attachment,
}

impl Copying {
    /// Whether `other` is the same copy, between the same folders.
    fn same(&self, other: &Copying) -> bool {
        self.cli == other.cli && self.scope.same(&other.scope) && self.between(&other.from, &other.onto)
    }

    fn between(&self, from: &Account, onto: &[Account]) -> bool {
        let same = |a: &Account, b: &Account| a.name == b.name && a.path == b.path;
        same(&self.from, from) && self.onto.len() == onto.len() && self.onto.iter().zip(onto).all(|(a, b)| same(a, b))
    }

    fn text(&self) -> String {
        let names: Vec<_> = self.onto.iter().map(Account::full).collect();
        let (lose, their, they_have) = match names.len() {
            1 => ("loses", "Its", "it has"),
            _ => ("lose", "Their", "they have"),
        };
        let goes = account_copy::listed(account_copy::goes(self.cli), self.cli);
        let stays = cap(&account_copy::listed(account_copy::stays(self.cli), self.cli));
        format!(
            "{} {lose} the settings {they_have} now, also those {} does not have, and {} the settings of {}.\n\n{their} own {goes} go too. {stays} \
             stay.\n\nLuna keeps no copy of what is replaced. It cannot be undone.",
            crate::library::list(&names),
            self.from.full(),
            if names.len() == 1 { "gets" } else { "get" },
            self.from.full(),
        )
    }
}

/// An account's limits, as far as they came.
#[derive(Clone, Debug, PartialEq)]
pub enum LimitsState {
    Loading,
    Got(Limits),
    Failed(String),
}

/// Something the page shows once it is read.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Read<T> {
    Reading,
    Got(T),
    Failed(String),
}

impl<T> From<Result<T, String>> for Read<T> {
    fn from(answer: Result<T, String>) -> Self {
        answer.map_or_else(Read::Failed, Read::Got)
    }
}

/// What the panel follows: which page is up is its own. `form`, the form of a
/// new account that asked, dead once that one is closed.
pub(super) enum Moved {
    Added {
        form: Weak<()>,
        provider: Provider,
        name: String,
    },
    NotAdded {
        form: Weak<()>,
        provider: Provider,
        name: String,
        why: String,
    },
    Renamed {
        provider: Provider,
        from: String,
        to: String,
    },
    /// What came of something asked on a page that is no longer up.
    Late {
        of: Option<Sel>,
        told: Result<String, String>,
    },
    /// The accounts folder was not changed.
    RootStays(String),
}

pub struct Place {
    this: WeakEntity<Self>,
    pub(super) models: Models,
    displayed_on: Option<Attachment>,
    pub accounts: Option<Vec<Account>>,
    accounts_request: u64,
    /// The last of them that was answered.
    accounts_read: u64,
    /// Why the accounts could not be listed.
    pub(super) list_error: Option<String>,
    /// The accounts agents may not spawn on, as `provider/name`, once read.
    /// This PC has the one list, for every place.
    pub blocked: Option<Vec<String>>,
    pub(super) blocked_error: Option<String>,
    /// By account path.
    pub limits: HashMap<String, LimitsState>,
    /// Accounts whose Refresh is waiting on its answer, by path.
    /// With the path's generation each was asked under (`Vitals::usage_gen`).
    refreshing: HashMap<String, u64>,
    pub sync: Option<SyncState>,
    /// Of the answers on their way only the last asked for counts.
    sync_request: u64,
    pub(super) sync_error: Option<String>,
    /// What the last Copy now did, by CLI.
    pub sync_note: HashMap<Provider, String>,
    pub(super) syncing: Option<Provider>,
    /// By account path, for the accounts whose page was up.
    pub(super) hooks: HashMap<String, Read<Vec<FileHooks>>>,
    pub(super) trusted: HashMap<String, Read<Vec<ClaudeTrustedFolder>>>,
    /// The folders all the place's Codex accounts trust.
    pub(super) codex_roots: Option<Read<Vec<String>>>,
    /// The account and the folder whose trust is being taken back.
    pub(super) untrusting: Option<(String, String)>,
    creating: bool,
    /// The account being renamed, and its name field.
    renaming: Option<Rename>,
    choice: Option<Rc<selectors::Question>>,
    /// The panel's: what an action opened gives the keyboard back to.
    focus: FocusHandle,
    pub(super) root: Option<AccountsRoot>,
    /// Why Luna does not know the folder.
    pub(super) root_error: Option<String>,
    root_request: u64,
    changing_root: bool,
    mutating_account: bool,
    /// The account whose deletion waits on a yes, with the folder the
    /// question names (`account_identity`), to which the yes is bound.
    deleting: Option<(Account, Identity, Attachment)>,
    /// The copy of the shared settings that waits on a yes.
    copying: Option<Copying>,
    /// The sign-in window over the panel, and its end told.
    login: Option<(Entity<LoginWindow>, Subscription)>,
    editor: Option<Entity<ConfigEditor>>,
    paste: Option<Entity<paste::Paste>>,
    pub(super) paste_offer: Option<Account>,
    checking_login: bool,
    login_offer: Option<String>,
    /// The page chosen, of whatever place: `error` and `said` are of it.
    page: Option<Sel>,
    /// It can be seen: a narrow window may have the list up in its place.
    page_up: bool,
    /// Why the last action did not go through.
    pub error: Option<String>,
    /// What the last one came to, where the page would not show it.
    pub(crate) said: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<Moved> for Place {}

fn connected(models: &Models, cx: &App) -> bool {
    models.core.read(cx).link().state == LinkState::Up
        && models.host.attachment_current()
        && crate::target_models(&models.host.binding().target, cx).is_some_and(|m| m.workspace == models.workspace)
}

impl Place {
    pub(crate) fn belongs_to(&self, models: &Models) -> bool {
        self.models.workspace == models.workspace
    }

    pub(super) fn new(models: Models, focus: FocusHandle, cx: &mut Context<Self>) -> Place {
        let subs = vec![
            cx.observe(&models.shell, |v, shell, cx| {
                v.reconcile(cx);
                let palette = shell.read(cx).palette();
                if let Some(editor) = &v.editor {
                    editor.update(cx, |e, cx| e.set_palette(palette, cx));
                }
                cx.notify();
            }),
            // Its link, and whether its settings read: both are said for it.
            cx.observe(&models.core, |v, _, cx| {
                v.reconcile(cx);
                cx.notify();
            }),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| {
                v.reconcile(cx);
                // The same core, which reads its settings again: it could
                // not list the accounts until now.
                if v.current().is_some() && v.accounts.is_none() {
                    v.load_initial(cx);
                }
            }),
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| {
                v.reconcile(cx);
                cx.notify();
            }),
        ];
        let mut place = Place {
            this: cx.weak_entity(),
            models,
            displayed_on: None,
            accounts: None,
            accounts_request: 0,
            accounts_read: 0,
            list_error: None,
            blocked: None,
            blocked_error: None,
            limits: HashMap::new(),
            refreshing: HashMap::new(),
            sync: None,
            sync_request: 0,
            sync_error: None,
            sync_note: HashMap::new(),
            syncing: None,
            hooks: HashMap::new(),
            trusted: HashMap::new(),
            codex_roots: None,
            untrusting: None,
            creating: false,
            renaming: None,
            choice: None,
            focus,
            root: None,
            root_error: None,
            root_request: 0,
            changing_root: false,
            mutating_account: false,
            deleting: None,
            copying: None,
            login: None,
            editor: None,
            paste: None,
            paste_offer: None,
            checking_login: false,
            login_offer: None,
            page: None,
            page_up: true,
            error: None,
            said: None,
            _subs: subs,
        };
        if place.models.core.read(cx).link().state == LinkState::Up {
            place.load_initial(cx);
        }
        place
    }

    pub(super) fn native(&self) -> bool {
        self.models.host.binding().target == Target::ThisPc
    }

    pub(super) fn target(&self) -> Target {
        self.models.host.binding().target
    }

    /// Up, and read through the link that is up now.
    pub(super) fn is_up(&self, cx: &App) -> bool {
        connected(&self.models, cx) && self.displayed_on.is_some()
    }

    /// What the banner says while the core cannot read Luna's settings,
    /// which name the accounts' folder.
    pub(super) fn unread(&self, cx: &App) -> Option<String> {
        crate::banner::settings_said(self.models.core.read(cx))
    }

    /// Its accounts, once they are listed and nothing is in the way.
    pub(super) fn listed(&self, cx: &App) -> Option<&[Account]> {
        self.accounts.as_deref().filter(|_| self.is_up(cx) && self.unread(cx).is_none())
    }

    /// A list newer than the one it has is on its way.
    pub(super) fn listing(&self) -> bool {
        self.accounts_request != self.accounts_read
    }

    /// The page `sel` is chosen now: what was said is of the one before.
    pub(super) fn page_is(&mut self, sel: Option<Sel>) {
        self.page = sel;
        (self.error, self.said) = (None, None);
    }

    /// Whether the page chosen can be seen.
    pub(super) fn page_up(&mut self, up: bool) {
        self.page_up = up;
    }

    /// What came of something asked on the page `of`: said there, or, with
    /// another one or the list up by now, by the panel, which names the
    /// account.
    fn tell(&mut self, of: Option<Sel>, told: Result<String, String>, cx: &mut Context<Self>) {
        if of != self.page || !self.page_up {
            cx.emit(Moved::Late { of, told });
            return;
        }
        (self.said, self.error) = match told {
            Ok(said) => (Some(said), None),
            Err(why) => (None, Some(why)),
        };
    }

    fn page_of(&self, a: &Account) -> Option<Sel> {
        Some(Sel::Account(self.target(), a.provider, a.name.clone()))
    }

    /// The account whose settings the others of its CLI copy, and whether it
    /// is gone: deleted by another program, or by a core that kept the choice.
    pub(super) fn source(&self, cli: Provider) -> Option<(&str, bool)> {
        let from = self.sync.as_ref()?.parent(cli)?;
        let there = self.accounts.iter().flatten().any(|a| a.provider == cli && a.name == from);
        Some((from, !there && !self.listing()))
    }

    /// Whether an action on an account can start.
    pub(super) fn free(&self) -> bool {
        !self.changing_root && !self.mutating_account
    }

    pub(super) fn can_sign_in(&self) -> bool {
        self.free() && self.login.is_none() && !self.checking_login
    }

    pub(super) fn can_add(&self, cx: &App) -> bool {
        self.is_up(cx) && self.unread(cx).is_none() && !self.creating && !self.changing_root
    }

    pub(super) fn cancel_login(&mut self, cx: &mut App) {
        if let Some((login, _)) = self.login.take() {
            login.update(cx, |v, cx| v.end(cx));
        }
    }

    /// The coordinator can change without replacing a healthy reader.
    /// Keep its live login, but invalidate all old questions and fields.
    pub(crate) fn reconcile(&mut self, cx: &mut Context<Self>) {
        let up = connected(&self.models, cx);
        if up && self.displayed_on.as_ref().is_some_and(|a| a.ensure_current().is_ok()) {
            return;
        }
        if !up && self.displayed_on.is_none() {
            return;
        }
        if !up || self.displayed_on.as_ref().is_none_or(|a| !a.same_reader(&Attachment::capture(&self.models.host))) {
            self.cancel_login(cx);
        }
        self.displayed_on = None;
        self.paste_offer = None;
        self.renaming = None;
        self.deleting = None;
        self.copying = None;
        self.choice = None;
        self.accounts = None;
        self.root_request += 1;
        self.creating = false;
        self.changing_root = false;
        self.mutating_account = false;
        if up {
            self.load_initial(cx);
        }
        cx.notify();
    }

    fn load_initial(&mut self, cx: &mut Context<Self>) {
        self.displayed_on = Some(Attachment::capture(&self.models.host));
        self.accounts = None;
        self.list_error = None;
        self.blocked = None;
        self.blocked_error = None;
        self.sync = None;
        self.sync_error = None;
        self.syncing = None;
        self.sync_note.clear();
        self.limits.clear();
        self.refreshing.clear();
        self.hooks.clear();
        self.trusted.clear();
        self.codex_roots = None;
        self.untrusting = None;
        self.error = None;
        self.said = None;
        self.load(cx);
        self.load_sync(cx);
        self.load_root(cx);
        cx.notify();
    }

    /// Where the accounts live. An environment has its own place for them.
    fn load_root(&mut self, cx: &mut Context<Self>) {
        self.root = None;
        self.root_error = None;
        if !self.native() {
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        let root = ask::<AccountsRoot>(&scope, cmd::GET_ACCOUNTS_ROOT, json!({}));
        let request = self.root_request;
        cx.spawn(async move |this, cx| {
            let result = root.await;
            let _ = this.update(cx, |v, cx| {
                if v.root_request == request && scope.ensure_current().is_ok() {
                    match result {
                        Ok(root) => v.root = Some(root),
                        Err(e) => v.root_error = Some(e),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads again what could not be read of the accounts and their folder.
    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        self.load_sync(cx);
        self.load_root(cx);
        cx.notify();
    }

    pub(super) fn act(&self, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = self.this.clone();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    /// `act`, on nothing but the core the control was drawn for.
    pub(super) fn act_on_display(&self, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let shown = self.displayed_on.clone();
        self.act(move |v, window, cx| {
            if shown.as_ref().is_some_and(|scope| v.still_displayed_on(scope)) {
                f(v, window, cx);
            }
        })
    }

    /// The accounts, and each one's limits; the switch of each, as it stands.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.load_blocked(cx);
        self.reload_accounts(cx);
    }

    pub(crate) fn reload_accounts(&mut self, cx: &mut Context<Self>) {
        self.accounts_request += 1;
        let request = self.accounts_request;
        let scope = Attachment::capture(&self.models.host);
        let answer = ask::<Vec<Account>>(&scope, cmd::LIST_ACCOUNTS, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if v.accounts_request != request {
                    return;
                }
                v.accounts_read = request;
                if scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(accounts) => {
                        v.list_error = None;
                        let fresh: Vec<Account> = accounts.iter().filter(|a| !v.limits.contains_key(&a.path)).cloned().collect();
                        v.limits.retain(|path, _| accounts.iter().any(|a| a.path == *path));
                        v.hooks.retain(|path, _| accounts.iter().any(|a| a.path == *path));
                        v.trusted.retain(|path, _| accounts.iter().any(|a| a.path == *path));
                        v.accounts = Some(accounts);
                        for a in fresh {
                            v.ask_limits_on(scope.clone(), &a, false, cx);
                        }
                    }
                    Err(e) => v.list_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The accounts agents may not spawn on (`agent_blocked_accounts`).
    pub(super) fn load_blocked(&mut self, cx: &mut Context<Self>) {
        if !self.native() {
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        let answer = ask::<Vec<String>>(&scope, cmd::AGENT_BLOCKED_ACCOUNTS, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(list) => (v.blocked, v.blocked_error) = (Some(list), None),
                    Err(e) => v.blocked_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether agents may spawn on an account of that name; so until the list
    /// is read.
    pub(super) fn may_use(&self, provider: Provider, name: &str) -> bool {
        let key = format!("{}/{name}", provider.key());
        self.blocked.as_ref().is_none_or(|b| !b.contains(&key))
    }

    #[cfg(test)]
    pub fn agents_may(&self, a: &Account) -> bool {
        self.may_use(a.provider, &a.name)
    }

    #[cfg(test)]
    pub fn set_agents_may(&mut self, a: &Account, allowed: bool, cx: &mut Context<Self>) {
        self.set_access(a.provider, &a.name, allowed, cx);
    }

    /// The switch of a name: agents may, or may not, spawn on an account of
    /// it, in every place. Refused while an update installs, as any change of
    /// an account is. The core answers the list as it is then.
    pub(crate) fn set_access(&mut self, provider: Provider, name: &str, allowed: bool, cx: &mut Context<Self>) {
        if !self.native() {
            return;
        }
        if let Err(why) = self.models.workspace.read(cx).unfrozen() {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let args = json!({ "provider": provider, "name": name, "allowed": allowed });
        self.run(cmd::SET_AGENT_ACCOUNT, args, cx, |v, list, cx| {
            v.blocked = serde_json::from_value(list).ok();
            if let Some(blocked) = v.blocked.clone() {
                v.models.status.update(cx, |status, cx| status.set_blocked(blocked, cx));
            }
        });
    }

    fn load_sync(&mut self, cx: &mut Context<Self>) {
        self.sync_request += 1;
        let request = self.sync_request;
        let scope = Attachment::capture(&self.models.host);
        let answer = ask::<SyncState>(&scope, cmd::SETTINGS_SYNC_STATE, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if v.sync_request != request || scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(s) => (v.sync, v.sync_error) = (Some(s), None),
                    Err(e) => v.sync_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// An account's limits; `force`, Refresh: past the CLI's cache and a
    /// 429 cool-off, renewing an expired token on the way. What comes back
    /// goes to the status bar's model too, which tells the core
    /// (`Vitals::took_limits`): a Refresh or a sign-in reaches the bar and the
    /// agents' usage at once, not at the bar's next poll.
    pub fn ask_limits(&mut self, a: &Account, force: bool, cx: &mut Context<Self>) {
        self.ask_limits_on(Attachment::capture(&self.models.host), a, force, cx);
    }

    fn ask_limits_on(&mut self, scope: Attachment, a: &Account, force: bool, cx: &mut Context<Self>) {
        let command = match a.provider {
            Provider::Claude => cmd::ACCOUNT_LIMITS,
            Provider::Codex => cmd::CODEX_LIMITS,
        };
        let answer = scope.call(command, json!({ "accountPath": a.path, "force": force }));
        let (path, provider) = (a.path.clone(), a.provider);
        let status = self.models.status.clone();
        // The path's generation as it is asked: an answer that comes after the
        // account went, or was made again, is not handed on, nor shown here.
        let generation = status.read(cx).usage_gen(&path);
        if force {
            self.refreshing.insert(path.clone(), generation);
        }
        self.limits.entry(path.clone()).or_insert(LimitsState::Loading);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            if let Ok(value) = &answer {
                status.update(cx, |s, cx| s.took_limits_on(&scope, provider.into(), &path, generation, value.clone(), cx));
            }
            let got = answer.and_then(|v: Value| Limits::read(provider, v));
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                // Its own Refresh is over; a newer one, asked since the
                // account was made again, still runs.
                if v.refreshing.get(&path) == Some(&generation) {
                    v.refreshing.remove(&path);
                }
                if v.models.status.read(cx).usage_gen(&path) == generation {
                    v.limits.insert(path, got.map_or_else(LimitsState::Failed, LimitsState::Got));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether a window or a question of its own is over the panel.
    pub(super) fn covered(&self) -> bool {
        self.login.is_some()
            || self.paste.is_some()
            || self.editor.is_some()
            || self.choice.is_some()
            || self.deleting.is_some()
            || self.copying.is_some()
            || self.renaming.is_some()
    }

    /// Esc and the close box: what is over the panel goes first, the last
    /// that `overlays` draws before the others.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if self.paste.is_some() {
            self.close_paste(window, cx);
            return false;
        }
        if self.editor.is_some() {
            self.close_editor(window, cx);
            return false;
        }
        if let Some((login, _)) = &self.login {
            login.update(cx, |l, cx| l.close(cx));
            return false;
        }
        !(self.deleting.take().is_some() || self.copying.take().is_some() || self.choice.take().is_some() || self.renaming.take().is_some())
    }

    /// Answers `then` once `command` is done; a failure is said on the page
    /// that is up now.
    fn run(
        &mut self,
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        let Some(scope) = self.edit_scope(cx) else { return };
        let answer = scope.call(command, args);
        let of = self.page.clone();
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                match got {
                    Ok(value) => {
                        if v.page == of {
                            v.error = None;
                        }
                        then(v, value, cx);
                    }
                    Err(e) => v.tell(of, Err(e), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn current(&self) -> Option<Attachment> {
        self.displayed_on.clone().filter(|scope| scope.ensure_current().is_ok())
    }

    pub(super) fn still_displayed_on(&self, scope: &Attachment) -> bool {
        self.current().is_some_and(|shown| shown.same(scope))
    }

    fn edit_scope(&mut self, cx: &mut Context<Self>) -> Option<Attachment> {
        if self.models.core.read(cx).link().state == LinkState::Up
            && let Some(scope) = self.displayed_on.as_ref().filter(|scope| self.still_displayed_on(scope))
        {
            return Some(scope.clone());
        }
        self.error = Some(Attachment::CHANGED.into());
        cx.notify();
        None
    }

    /// Makes an account of `provider` called `name`, and opens its sign-in
    /// over the panel: a fresh folder has no login, and the CLI's own login
    /// run in it is what puts one there. The account signed in is the one the
    /// core says it made, and only on the very folder it made (`Made::id`):
    /// one put in its place meanwhile, or the root led elsewhere, gets no
    /// login, nor does one whose `form` was closed before the answer. What
    /// came of it is told as `Moved`; an error here, nothing was asked.
    pub(super) fn create(
        &mut self,
        form: &Rc<()>,
        provider: Provider,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.accounts.iter().flatten().any(|a| a.provider == provider && a.name == name) {
            return Err(format!("{}/{name} is there already.", provider.key()));
        }
        if self.creating || self.changing_root {
            return Err("Luna is still at work on the accounts.".into());
        }
        let scope = self.current().ok_or(Attachment::CHANGED)?;
        self.creating = true;
        cx.notify();
        let answer = scope.call(cmd::CREATE_ACCOUNT, json!({ "provider": provider, "name": name }));
        // The workspace lists the accounts again itself, this window open or not.
        let answer = self.models.workspace.update(cx, |w, cx| w.accounts_changed_by(answer, cx));
        let (form, name) = (Rc::downgrade(form), name.to_owned());
        cx.spawn_in(window, async move |this, cx| {
            let got = answer.await;
            let _ = this.update_in(cx, |v, window, cx| {
                if !v.still_displayed_on(&scope) {
                    return cx.emit(Moved::NotAdded { form, provider, name, why: Attachment::CHANGED.into() });
                }
                v.creating = false;
                match got {
                    Ok(made) => {
                        let waited = form.upgrade().is_some();
                        cx.emit(Moved::Added { form, provider, name });
                        v.load(cx);
                        match serde_json::from_value::<Made>(made) {
                            Ok(Made { account, id }) => {
                                // A new account's numbers are its own: none
                                // kept of one that had its name before.
                                v.models.status.update(cx, |s, cx| s.forget_usage(&account.path, cx));
                                if waited {
                                    v.open_login(scope, account, Some(id), window, cx);
                                }
                            }
                            Err(e) => log::warn!("accounts: the new account's answer is not one: {e}"),
                        }
                    }
                    Err(why) => cx.emit(Moved::NotAdded { form, provider, name, why }),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn start_rename(&mut self, a: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.changing_root || self.mutating_account || self.choice.is_some() {
            return;
        }
        if let Some(why) = self.models.workspace.read(cx).list_wait() {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let Some(scope) = self.current() else { return };
        let named = ask::<Identity>(&scope, cmd::ACCOUNT_IDENTITY, json!({ "provider": a.provider, "name": a.name }));
        let field = cx.new(|cx| InputState::new(window, cx).default_value(a.name.clone()));
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, _, cx| match e {
            InputEvent::PressEnter { .. } => this.commit_rename(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        field.update(cx, |f, cx| f.focus(window, cx));
        self.renaming = Some(Rename { account: a, field: field.clone(), identity: None, scope });
        cx.spawn(async move |this, cx| {
            let result = named.await;
            let _ = this.update(cx, |v, cx| {
                let Some(rename) = v.renaming.as_mut().filter(|rename| rename.field == field) else { return };
                let why = match result {
                    Ok(id) if id.path == rename.account.path => {
                        rename.identity = Some(id);
                        return cx.notify();
                    }
                    Ok(_) => "The account folder has changed. Open the account again.".into(),
                    Err(e) => e,
                };
                let of = v.renaming.take().and_then(|rename| v.page_of(&rename.account));
                v.tell(of, Err(why), cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Renames the account's folder; every chat on it follows (the core's).
    pub fn commit_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming.as_ref().is_none_or(|rename| rename.identity.is_none()) {
            return;
        }
        let Some(Rename { account, field, identity: Some(id), scope }) = self.renaming.take() else { return };
        let to = field.read(cx).value().trim().to_string();
        cx.notify();
        if to.is_empty() || to == account.name {
            return;
        }
        self.rename_on(scope, &account, &to, &id, cx);
    }

    /// The chats on it follow, as the page's store does: the workspace
    /// renames and has them follow (`rename_account_on_host`), so they do
    /// even when this window is closed before the answer; here only what
    /// it said is shown. Not before the chat list has come, which would
    /// put the old name back.
    #[cfg(test)]
    pub(crate) fn rename(&mut self, a: &Account, to: &str, id: &Identity, cx: &mut Context<Self>) {
        self.rename_on(Attachment::capture(&self.models.host), a, to, id, cx);
    }

    /// Delete...: the account's folder named first (`account_identity`),
    /// its path and its identity on the drive; the question asks of that one.
    /// Not before the chat list has come: the question names the chats on it.
    pub fn ask_delete_of(&mut self, a: Account, cx: &mut Context<Self>) {
        if self.changing_root || self.mutating_account {
            return;
        }
        if let Some(why) = self.models.workspace.read(cx).list_wait() {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let Some(scope) = self.current() else { return };
        let named = ask::<Identity>(&scope, cmd::ACCOUNT_IDENTITY, json!({ "provider": a.provider, "name": a.name }));
        let request = self.root_request;
        cx.spawn(async move |this, cx| {
            let got = named.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) || v.root_request != request || v.changing_root || v.mutating_account {
                    return;
                }
                match got {
                    Ok(id) if id.path == a.path => v.deleting = Some((a, id, scope)),
                    Ok(_) => v.tell(v.page_of(&a), Err("The account folder has changed. Open the account again.".into()), cx),
                    Err(e) => v.tell(v.page_of(&a), Err(e), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The yes: deleted only while the folder is still the one the question
    /// named (`delete_account_checked`).
    #[cfg(test)]
    pub(crate) fn delete(&mut self, a: &Account, id: &Identity, cx: &mut Context<Self>) {
        self.delete_on(&Attachment::capture(&self.models.host), a, id, cx);
    }

    fn delete_on(&mut self, scope: &Attachment, a: &Account, id: &Identity, cx: &mut Context<Self>) {
        if !self.still_displayed_on(scope) || self.changing_root || self.mutating_account {
            return;
        }
        if let Some(why) = self.models.workspace.read(cx).list_wait() {
            self.error = Some(why);
            cx.notify();
            return;
        }
        let args = json!({ "provider": a.provider, "name": a.name, "path": id.path, "id": id.id });
        let answer = scope.call(cmd::DELETE_ACCOUNT_CHECKED, args);
        let answer = self.models.workspace.update(cx, |w, cx| w.accounts_changed_by(answer, cx));
        self.mutation(answer, self.page_of(a), None, cx);
    }

    /// Waits for a change of the account whose page is `of`, `then` told once
    /// it went through. Whose settings the others copy is read again too: the
    /// core has it follow a rename, and forgets an account deleted.
    fn mutation(&mut self, answer: Answer, of: Option<Sel>, then: Option<Moved>, cx: &mut Context<Self>) {
        let Some(scope) = self.current() else { return };
        self.mutating_account = true;
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.mutating_account = false;
                match result {
                    Ok(_) => {
                        if v.page == of {
                            v.error = None;
                        }
                        if let Some(moved) = then {
                            cx.emit(moved);
                        }
                        v.load(cx);
                        v.sync = None;
                        v.load_sync(cx);
                    }
                    Err(why) => v.tell(of, Err(why), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens a file of an account's folder in the editor the file viewer uses.
    pub(super) fn open_file(&mut self, a: &Account, file: &str, cx: &mut Context<Self>) {
        let path = std::path::Path::new(&a.path).join(file);
        let of = self.page.clone();
        let scope = Attachment::capture(&self.models.host);
        let answer = scope.call(crate::host::cmd::OPEN_TEXT_FILE_EDITOR, json!({ "path": path.to_string_lossy() }));
        let file = file.to_owned();
        cx.spawn(async move |this, cx| {
            let Err(why) = answer.await else { return };
            let _ = this.update(cx, |v, cx| {
                if v.still_displayed_on(&scope) {
                    v.tell(of, Err(format!("{file} did not open: {why}")), cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn set_parent(&mut self, p: Provider, parent: Option<String>, cx: &mut Context<Self>) {
        self.run(cmd::SET_SETTINGS_PARENT, json!({ "provider": p, "parent": parent }), cx, |v, value, _| {
            v.sync_request += 1;
            v.sync = serde_json::from_value(value).ok();
        });
    }

    pub fn set_sync_on_start(&mut self, on: bool, cx: &mut Context<Self>) {
        self.run(cmd::SET_SETTINGS_SYNC_ON_START, json!({ "on": on }), cx, |v, value, _| {
            v.sync_request += 1;
            v.sync = serde_json::from_value(value).ok();
        });
    }

    /// What a copy for `cli` would do now: from which account, onto which. None
    /// while no account is copied, or the accounts are not read.
    fn to_copy(&self, cli: Provider) -> Option<(Account, Vec<Account>)> {
        let (from, _) = self.source(cli).filter(|(_, gone)| !gone)?;
        let (from, onto): (Vec<_>, Vec<_>) =
            self.accounts.as_ref()?.iter().filter(|a| a.provider == cli).cloned().partition(|a| a.name == from);
        Some((from.into_iter().next()?, onto))
    }

    /// Copy now...: it asks first, for the settings it replaces are kept nowhere.
    pub fn ask_sync(&mut self, cli: Provider, cx: &mut Context<Self>) {
        if self.syncing.is_some() || !self.free() {
            return;
        }
        let Some((from, onto)) = self.to_copy(cli) else { return };
        let Some(scope) = self.edit_scope(cx) else { return };
        match onto.is_empty() {
            true => self.sync_now(cli, cx),
            false => self.copying = Some(Copying { cli, from, onto, scope }),
        }
        cx.notify();
    }

    /// The yes: only to the copy that was asked about.
    fn copy_asked(&mut self, asked: &Copying, cx: &mut Context<Self>) {
        if !self.copying.as_ref().is_some_and(|up| up.same(asked)) {
            return;
        }
        self.copying = None;
        cx.notify();
        if !self.still_displayed_on(&asked.scope) {
            return;
        }
        match self.to_copy(asked.cli) {
            Some((from, onto)) if asked.between(&from, &onto) => self.sync_now(asked.cli, cx),
            _ => {
                self.sync_note.insert(asked.cli, "The accounts changed while Luna asked, so nothing was copied.".into());
            }
        }
    }

    /// Copies the parent's settings onto the others of its CLI now.
    pub fn sync_now(&mut self, p: Provider, cx: &mut Context<Self>) {
        if self.syncing.is_some() {
            return;
        }
        let Some(scope) = self.edit_scope(cx) else { return };
        self.syncing = Some(p);
        let answer = ask::<SyncReport>(&scope, cmd::SYNC_SETTINGS_NOW, json!({ "provider": p }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.syncing = None;
                // A settings file has its account's hooks too.
                v.hooks.clear();
                v.sync_note.insert(p, got.map_or_else(|e| e, |r| r.said()));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sign in: the account's CLI login in a terminal over this window.
    pub fn sign_in(&mut self, a: Account, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scope) = self.current() {
            self.open_login(scope, a, None, window, cx);
        }
    }

    /// The login of `a`; `bound`, the identity its folder must still have
    /// where it is the one just made.
    fn open_login(&mut self, scope: Attachment, a: Account, bound: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.login.is_some() || self.checking_login || scope.ensure_current().is_err() {
            return;
        }
        if self.native() {
            self.start_login(scope, a, bound, None, window, cx);
            return;
        }
        self.checking_login = true;
        cx.spawn_in(window, async move |this, cx| {
            let offer = paste::before_login(&scope, &a, bound.as_deref()).await;
            let _ = this.update_in(cx, |v, window, cx| {
                v.checking_login = false;
                if v.still_displayed_on(&scope) {
                    let bound = bound.or_else(|| offer.as_ref().map(|(id, _)| id.clone()));
                    let offer = offer.and_then(|(id, eligible)| eligible.then_some(id));
                    v.start_login(scope, a, bound, offer, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_login(
        &mut self,
        scope: Attachment,
        a: Account,
        bound: Option<String>,
        offer: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.login_offer = offer;
        let models = self.models.clone();
        let login = cx.new(|cx| LoginWindow::new(models, scope, a, bound, window, cx));
        let sub = cx.subscribe(&login, |this, _, _: &Closed, cx| this.login_closed(cx));
        self.login = Some((login, sub));
        cx.notify();
    }

    /// The sign-in window is done (the CLI exited, or it was closed): the
    /// accounts are listed again, and the account's limits asked past the
    /// cache, as its sign-in state may have changed.
    fn login_closed(&mut self, cx: &mut Context<Self>) {
        let Some((login, _)) = self.login.take() else { return };
        let (account, scope) = (login.read(cx).account().clone(), login.read(cx).scope());
        login.update(cx, |l, cx| l.end(cx));
        self.load(cx);
        self.ask_limits_on(scope.clone(), &account, true, cx);
        if let Some(id) = self.login_offer.take() {
            let offer = paste::after_login(&scope, &account, &id);
            cx.spawn(async move |this, cx| {
                if offer.await == Ok(true) {
                    let _ = this.update(cx, |v, cx| {
                        if v.still_displayed_on(&scope) {
                            v.paste_offer = Some(account);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    /// Whether the sign-in terminal has the keyboard: Esc is then the CLI's,
    /// not this window's.
    pub fn login_has_keyboard(&self, window: &Window, cx: &App) -> bool {
        self.login.as_ref().is_some_and(|(l, _)| l.read(cx).terminal_has_keyboard(window, cx))
    }

    pub(super) fn open_editor(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.changing_root || self.mutating_account {
            return;
        }
        let Some(host) = self.current() else { return };
        let p = self.models.shell.read(cx).palette();
        let close = self.act(Self::close_editor);
        self.editor = Some(cx.new(|cx| ConfigEditor::new(host, account, close, p, window, cx)));
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(|e| e.update(cx, |e, cx| e.may_close(window, cx))) {
            self.editor = None;
            // The file has the account's hooks too.
            self.hooks.clear();
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// The account's hooks, in Library in the panel's place; `add`, with the
    /// form of a new one open.
    pub(super) fn open_hooks(&mut self, account: Account, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.free() {
            return;
        }
        let Some(host) = self.current() else { return };
        let account = crate::library::AccountRef { provider: account.provider, name: account.name };
        crate::panels::open_account_hooks(host.target().clone(), account, add, window, cx);
    }

    /// What the page of `a` shows besides its limits, read once for it;
    /// `again`, read anew, what is there staying up meanwhile.
    pub(super) fn read_details(&mut self, a: &Account, again: bool, cx: &mut Context<Self>) {
        if self.current().is_none() {
            return;
        }
        if again || !self.hooks.contains_key(&a.path) {
            self.read_hooks(a, cx);
        }
        match a.provider {
            Provider::Claude if again || !self.trusted.contains_key(&a.path) => self.read_trusted(a, cx),
            Provider::Codex if again || self.codex_roots.is_none() => self.read_roots(cx),
            _ => {}
        }
    }

    fn read_hooks(&mut self, a: &Account, cx: &mut Context<Self>) {
        let Some(scope) = self.current() else { return };
        self.hooks.entry(a.path.clone()).or_insert(Read::Reading);
        let (path, provider, name) = (a.path.clone(), a.provider, a.name.clone());
        cx.spawn(async move |this, cx| {
            let result = async {
                let args = json!({ "provider": provider, "name": name });
                let identity = ask::<Identity>(&scope, cmd::EDIT_ACCOUNT_IDENTITY, args).await?;
                let args = json!({ "provider": provider, "name": name, "accountId": identity.id });
                ask::<Vec<FileHooks>>(&scope, cmd::ACCOUNT_HOOKS, args).await
            }
            .await;
            let _ = this.update(cx, |v, cx| {
                if v.still_displayed_on(&scope) {
                    v.hooks.insert(path, result.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn read_trusted(&mut self, a: &Account, cx: &mut Context<Self>) {
        let Some(scope) = self.current() else { return };
        self.trusted.entry(a.path.clone()).or_insert(Read::Reading);
        let path = a.path.clone();
        let answer = ask::<Vec<ClaudeTrustedFolder>>(&scope, cmd::CLAUDE_TRUSTED_FOLDERS, json!({ "accountPath": path }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if v.still_displayed_on(&scope) {
                    v.trusted.insert(path, got.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn read_roots(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.current() else { return };
        self.codex_roots.get_or_insert(Read::Reading);
        let answer = ask::<Vec<String>>(&scope, cmd::CODEX_TRUSTED_ROOTS, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if v.still_displayed_on(&scope) {
                    v.codex_roots = Some(got.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Takes a Claude Code account's trust in a folder back. The list is read
    /// again however it went: a folder in it may have been gone already.
    pub(super) fn untrust(&mut self, a: &Account, folder: ClaudeTrustedFolder, cx: &mut Context<Self>) {
        if self.untrusting.is_some() {
            return;
        }
        let Some(scope) = self.edit_scope(cx) else { return };
        self.untrusting = Some((a.path.clone(), folder.folder.clone()));
        (self.error, self.said) = (None, None);
        let answer = scope.call(cmd::CLAUDE_UNTRUST_FOLDER, json!({ "accountPath": a.path, "folder": folder.folder }));
        let a = a.clone();
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.untrusting = None;
                let shown = |path: &str| scope.session_paths().display(path).into_owned();
                let told = got.map(|removed| {
                    let (who, place) = (a.full(), shown(&folder.folder));
                    // A core of before answers nothing.
                    match &folder.without {
                        _ if removed == Value::Bool(false) => format!("{who} had taken its trust in {place} back already."),
                        ClaudeWithout::Through(through) => {
                            format!("{who} still works in {place} without asking: it trusts {}.", shown(through))
                        }
                        ClaudeWithout::Asks => format!("{who} asks again before it works in {place}."),
                        ClaudeWithout::Unknown => {
                            format!("{who} no longer trusts {place} by name. Claude Code may still trust it all the same.")
                        }
                        ClaudeWithout::Unused => format!("{place} is off the list of {who}. Claude Code did not use this one."),
                    }
                });
                v.tell(v.page_of(&a), told, cx);
                v.read_trusted(&a, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn change_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = Attachment::capture(&self.models.host);
        if scope.session_paths().is_guest() || !self.can_change_root(cx) {
            return;
        }
        let pick = Pick { kind: PickKind::Folder, title: Some("The accounts folder".into()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            let _ = this.update(cx, |v, cx| match result {
                _ if scope.ensure_current().is_err() => {}
                Ok(Some(path)) => v.set_root_on(&scope, path.to_string_lossy().into_owned(), cx),
                Ok(None) => {}
                Err(e) => cx.emit(Moved::RootStays(e)),
            });
        })
        .detach();
    }

    pub(super) fn can_change_root(&self, cx: &App) -> bool {
        self.native()
            && !self.changing_root
            && !self.creating
            && !self.mutating_account
            && self.editor.as_ref().is_none_or(|editor| !editor.read(cx).saving())
    }

    /// Another accounts folder; empty, Luna's own.
    pub(crate) fn set_root(&mut self, path: String, cx: &mut Context<Self>) {
        self.set_root_on(&Attachment::capture(&self.models.host), path, cx);
    }

    fn set_root_on(&mut self, scope: &Attachment, path: String, cx: &mut Context<Self>) {
        if !self.still_displayed_on(scope) || !self.can_change_root(cx) {
            return;
        }
        self.root_request += 1;
        self.renaming = None;
        self.deleting = None;
        self.copying = None;
        self.editor = None;
        self.changing_root = true;
        let scope = scope.clone();
        let answer = scope.call(cmd::SET_ACCOUNTS_ROOT, json!({ "path": path }));
        let answer = self.models.workspace.update(cx, |w, cx| w.accounts_changed_by(answer, cx));
        cx.spawn(async move |this, cx| {
            let result = answer.await.and_then(|value| serde_json::from_value::<AccountsRoot>(value).map_err(|e| e.to_string()));
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.changing_root = false;
                match result {
                    Ok(root) => {
                        v.error = None;
                        v.root_error = None;
                        v.root = Some(root);
                        v.accounts = None;
                        v.load(cx);
                        v.load_sync(cx);
                    }
                    Err(e) => cx.emit(Moved::RootStays(e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Place {
    /// Whether a Refresh of the account at `path` runs.
    pub fn refreshing(&self, path: &str) -> bool {
        self.refreshing.contains_key(path)
    }

    /// The windows an action of this place's opened, over the panel.
    pub(super) fn overlays(&self, p: &Palette, cx: &App) -> Vec<AnyElement> {
        let mut over = Vec::new();
        over.extend(self.renaming.as_ref().map(|rename| self.rename_sheet(rename, p, cx).into_any_element()));
        over.extend(self.choice.as_ref().map(|question| self.selector_question(question, p).into_any_element()));
        let deleting = self.deleting.clone();
        over.extend(deleting.map(|(a, id, scope)| self.question(a, id, scope, cx).render(p, "accounts-ask").into_any_element()));
        over.extend(self.copying.clone().map(|asked| self.copy_question(asked).render(p, "accounts-copy-ask").into_any_element()));
        over.extend(self.login.as_ref().map(|(login, _)| login.clone().into_any_element()));
        over.extend(self.editor.clone().map(IntoElement::into_any_element));
        over.extend(self.paste.clone().map(IntoElement::into_any_element));
        over
    }

    fn rename_sheet(&self, rename: &Rename, p: &Palette, cx: &App) -> Div {
        let name = rename.field.read(cx).value();
        let ready = rename.identity.is_some() && !name.trim().is_empty() && name.trim() != rename.account.name;
        let close = self.act(|v, window, cx| {
            v.renaming = None;
            v.focus.focus(window, cx);
            cx.notify();
        });
        let ok = self.act_on_display(|v, window, cx| {
            v.focus.focus(window, cx);
            v.commit_rename(cx);
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .child(div().font_weight(FontWeight::BOLD).child("New name"))
            .child(ui::field(p, &rename.field, true).selector(|| "accounts-rename-name".into()))
            .child(ui::note(p, "Its folder is renamed, and its chats go with it. Close the chats and helpers on it first."));
        let cancel = Button::new("accounts-rename-cancel", "Cancel").on_click_rc(close.clone()).render(p).focusable().tab_stop(true);
        let ok = Button::new("accounts-rename-ok", "Rename").gel().enabled(ready).on_click_rc(ok).render(p);
        let ok = if ready { ok.focusable().tab_stop(true) } else { ok };
        let title = format!("Rename {}", rename.account.full());
        ui::sheet(p, "accounts-rename-sheet", title, u(440.), close, body, div().flex().justify_end().gap(u(6.)).child(cancel).child(ok))
    }

    fn question(&self, a: Account, id: Identity, scope: Attachment, cx: &App) -> Confirm {
        Confirm {
            title: crate::target_text(scope.target(), format!("Delete {}?", a.full()), cx).into(),
            body: self.question_text(&a, &id, cx).into(),
            yes: "Delete".into(),
            danger: true,
            on_yes: Some(self.act_on_display(move |v, _, cx| {
                if !v.deleting.as_ref().is_some_and(|(current, identity, _)| current == &a && identity == &id) {
                    return;
                }
                v.deleting = None;
                v.delete_on(&scope, &a, &id, cx);
            })),
            on_no: self.act(|v, _, cx| {
                v.deleting = None;
                cx.notify();
            }),
        }
    }

    fn copy_question(&self, asked: Copying) -> Confirm {
        Confirm {
            title: format!("Copy the settings of {}?", asked.from.full()).into(),
            body: asked.text().into(),
            yes: "Copy".into(),
            danger: true,
            on_yes: Some(self.act_on_display(move |v, _, cx| v.copy_asked(&asked, cx))),
            on_no: self.act(|v, _, cx| {
                v.copying = None;
                cx.notify();
            }),
        }
    }

    /// What the question says: the folder, the chats set to the account,
    /// which have nowhere to start once it is gone, and what stays.
    fn question_text(&self, a: &Account, id: &Identity, cx: &App) -> String {
        let folder = self.models.host.session_paths().full_display(&id.path).into_owned();
        let mut text = format!("This deletes the folder {folder} with its sign-in and settings. It cannot be undone.");
        let chats = self.models.workspace.read(cx).chats_on(a.provider.into(), &a.name);
        if !chats.is_empty() {
            const NAMED: usize = 5;
            let named: Vec<&str> = chats.iter().take(NAMED).map(String::as_str).collect();
            let more = chats.len().saturating_sub(NAMED);
            text += &format!(
                "\n\nThese chats run on it: {}{}. They cannot start until you give them another account.",
                named.join(", "),
                if more > 0 { format!(" and {more} more") } else { String::new() }
            );
        }
        text += &self.copies_text(a);
        let who = super::state::company(a.provider);
        text + &format!("\n\nThe account at {who} stays, and other PCs stay signed in.")
    }

    /// What becomes of the accounts that copy the settings of `a`.
    fn copies_text(&self, a: &Account) -> String {
        let others: Vec<&Account> = self.accounts.iter().flatten().filter(|o| o.provider == a.provider && o.name != a.name).collect();
        let copied = self.sync.as_ref().map(|sync| sync.parent(a.provider) == Some(a.name.as_str()));
        match (copied, others.as_slice()) {
            (_, []) | (Some(false), _) => String::new(),
            (None, _) => "\n\nLuna has not read whether other accounts copy its settings.".into(),
            (_, [one]) => {
                format!("\n\n{} copies its settings from this one. It keeps those it has now, as its own.", one.full())
            }
            _ => format!(
                "\n\nThe other {} accounts copy their settings from this one. Each keeps those it has now, and copies no more until you \
                 choose another account in Shared settings.",
                a.provider.label()
            ),
        }
    }

    /// For the tests: the account whose deletion asks.
    #[cfg(test)]
    pub fn asking_delete(&self) -> Option<&Account> {
        self.deleting.as_ref().map(|(a, _, _)| a)
    }

    /// Delete... on the `i`th account: its deletion asks first.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn ask_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(a) = self.accounts.as_ref().and_then(|a| a.get(i)).cloned() {
            self.ask_delete_of(a, cx);
        }
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn edit_nth(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.accounts.as_ref().and_then(|a| a.get(i)).cloned() {
            self.open_editor(a, window, cx);
        }
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn editor_drive(&mut self, verb: &str, rest: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.update(cx, |e, cx| e.drive(verb, rest, window, cx)))
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn hooks_nth(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let account = self.accounts.as_ref().and_then(|accounts| accounts.get(i).cloned());
        account.map(|account| self.open_hooks(account, false, window, cx)).is_some()
    }

    #[cfg(test)]
    pub(crate) fn editor_state(&self, cx: &App) -> Option<(String, bool, bool, bool)> {
        self.editor.as_ref().map(|editor| editor.read(cx).test_state(cx))
    }

    #[cfg(test)]
    pub(crate) fn rename_field(&self) -> Option<Entity<InputState>> {
        self.renaming.as_ref().map(|rename| rename.field.clone())
    }

    #[cfg(test)]
    pub(crate) fn root_state(&self, cx: &App) -> (bool, Option<&str>) {
        (self.can_change_root(cx), self.root_error.as_deref())
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn rename_to(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.renaming {
            rename.field.update(cx, |f, cx| f.set_value(name.to_owned(), window, cx));
            self.commit_rename(cx);
        }
    }

    #[cfg(luna_test)]
    pub(crate) fn account_state(&self, cx: &App) -> String {
        let target = crate::target_name(&self.models.host.binding().target, cx).unwrap_or("Removed");
        let ready = self.renaming.as_ref().is_some_and(|r| r.identity.is_some());
        // Only the isolated fake CLI acceptance run needs account names.
        let names = if std::env::var_os("LUNA_FAKE_CLI").is_some() {
            self.accounts.iter().flatten().map(|a| format!("{}/{}", a.provider.key(), a.name)).collect::<Vec<_>>().join(",")
        } else {
            String::new()
        };
        if self.models.host.session_paths().is_guest() && std::env::var("LUNA_TEST_PROVIDER_PROBE").as_deref() == Ok(target) {
            let fixture = |a: &Account| a.name == format!("acceptance-{}", a.provider.key());
            let count = self.accounts.as_ref().filter(|list| list.iter().all(fixture)).map(Vec::len);
            let deleting = self.deleting.as_ref().is_some_and(|(a, _, _)| fixture(a));
            return format!("target {target} probe {count:?} deleting {deleting}");
        }
        // How many folders each account whose page was up trusts.
        let mut trusted: Vec<_> =
            self.trusted.values().filter_map(|read| if let Read::Got(l) = read { Some(l.len()) } else { None }).collect();
        trusted.sort_unstable();
        format!("target {target} accounts [{names}] rename-ready {ready} trusted {trusted:?}")
    }

    /// Trust in the `n`th folder of `a` taken back, as its Remove does.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(super) fn untrust_nth(&mut self, a: &Account, n: usize, cx: &mut Context<Self>) -> bool {
        let Some(Read::Got(folders)) = self.trusted.get(&a.path) else { return false };
        let Some(folder) = folders.get(n).cloned() else { return false };
        self.untrust(a, folder, cx);
        true
    }

    /// The `i`th account's name in edit, as its Rename starts it (the driver's).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn rename_nth(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.accounts.as_ref().and_then(|a| a.get(i)).cloned() {
            self.start_rename(a, window, cx);
        }
    }

    /// Sign in on the `i`th account, as its button does (the driver's).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn sign_in_nth(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = self.accounts.as_ref().and_then(|a| a.get(i)).cloned() {
            self.sign_in(a, window, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn copied_from(&self, cli: Provider) -> Option<(String, bool)> {
        self.source(cli).map(|(from, gone)| (from.to_owned(), gone))
    }

    /// What the Delete question says, while one is up.
    #[cfg(test)]
    pub fn asking_text(&self, cx: &App) -> Option<String> {
        self.deleting.as_ref().map(|(a, id, _)| self.question_text(a, id, cx))
    }

    /// What the question before Copy now says, while it is up.
    #[cfg(test)]
    pub fn copy_text(&self) -> Option<String> {
        self.copying.as_ref().map(Copying::text)
    }

    /// The sign-in window's session and its phase, for the driver's `panels`.
    #[cfg(luna_test)]
    pub fn login_state(&self, cx: &App) -> Option<String> {
        self.login.as_ref().map(|(l, _)| l.read(cx).state(cx))
    }

    /// The sign-in window up, for the tests.
    #[cfg(test)]
    pub fn login(&self) -> Option<Entity<LoginWindow>> {
        self.login.as_ref().map(|(l, _)| l.clone())
    }

    /// The question up answered yes, as its button does (the driver's).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn answer_yes(&mut self, cx: &mut Context<Self>) {
        if let Some((a, id, scope)) = self.deleting.take() {
            self.delete_on(&scope, &a, &id, cx);
        } else if let Some(asked) = self.copying.clone() {
            self.copy_asked(&asked, cx);
        }
    }
}
