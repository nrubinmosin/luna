//! The accounts window's view, and what each of its controls asks of the host.

mod paste;
mod selectors;
mod targets;

use super::editor::ConfigEditor;
use super::hooks::HooksDialog;
use super::login::{Closed, LoginWindow};
use super::{Account, AccountsRoot, Identity, Limits, SyncReport, SyncState, badge, label};
use crate::desktop::{Pick, PickKind};
use crate::host::{Answer, Attachment};
use crate::kit::{self as ui, Button, Confirm, DropItem, Dropdown, OnClick, Tipped, Tone};
use crate::models::{Models, NewEpoch};
use crate::panels::{PanelLayer, Provider, ask, cmd};
use crate::scale::u;
use crate::theme::Palette;
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle,
    SharedString, Styled, Subscription, WeakEntity, Window, div,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;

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

/// An account's limits, as far as they came.
#[derive(Clone, Debug, PartialEq)]
pub enum LimitsState {
    Loading,
    Got(Limits),
    Failed(String),
}

pub struct AccountsPanel {
    models: Models,
    layer: WeakEntity<PanelLayer>,
    displayed_on: Option<Attachment>,
    pub accounts: Option<Vec<Account>>,
    accounts_request: u64,
    /// The accounts agents may not spawn on, as `provider/name`, once read.
    pub blocked: Option<Vec<String>>,
    /// By account path.
    pub limits: HashMap<String, LimitsState>,
    /// Accounts whose Refresh is waiting on its answer, by path.
    /// With the path's generation each was asked under (`Vitals::usage_gen`).
    refreshing: HashMap<String, u64>,
    pub sync: Option<SyncState>,
    /// What the last Sync now did, by CLI.
    pub sync_note: HashMap<Provider, String>,
    syncing: Option<Provider>,
    creating: bool,
    pub add_provider: Provider,
    add_name: Entity<InputState>,
    /// The account being renamed, and its name field.
    renaming: Option<Rename>,
    choice: Option<Rc<selectors::Question>>,
    /// The drop-down list open, by its selector.
    pub menu: Option<String>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    root: Option<AccountsRoot>,
    root_error: Option<String>,
    root_request: u64,
    changing_root: bool,
    mutating_account: bool,
    /// The account whose deletion waits on a yes, with the folder the
    /// question names (`account_identity`), to which the yes is bound.
    deleting: Option<(Account, Identity, Attachment)>,
    /// The sign-in window over this one, and its end told.
    login: Option<(Entity<LoginWindow>, Subscription)>,
    editor: Option<Entity<ConfigEditor>>,
    hooks: Option<Entity<HooksDialog>>,
    paste: Option<Entity<paste::Paste>>,
    paste_offer: Option<Account>,
    checking_login: bool,
    login_offer: Option<String>,
    pub error: Option<String>,
    _subs: Vec<Subscription>,
}

impl AccountsPanel {
    pub(crate) fn belongs_to(&self, models: &Models) -> bool {
        self.models.workspace == models.workspace
    }

    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> AccountsPanel {
        let add_name = cx.new(|cx| InputState::new(window, cx).placeholder("Account name, e.g. work"));
        let subs = vec![
            cx.observe(&models.shell, |v, shell, cx| {
                v.reconcile(cx);
                let palette = shell.read(cx).palette();
                if let Some(editor) = &v.editor {
                    editor.update(cx, |e, cx| e.set_palette(palette, cx));
                }
                if let Some(hooks) = &v.hooks {
                    hooks.update(cx, |h, cx| h.set_palette(palette, cx));
                }
                cx.notify();
            }),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| v.reconcile(cx)),
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| {
                v.reconcile(cx);
                cx.notify();
            }),
            cx.subscribe_in(&add_name, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.create(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        let mut panel = AccountsPanel {
            models,
            layer,
            displayed_on: None,
            accounts: None,
            accounts_request: 0,
            blocked: None,
            limits: HashMap::new(),
            refreshing: HashMap::new(),
            sync: None,
            sync_note: HashMap::new(),
            syncing: None,
            creating: false,
            add_provider: Provider::Claude,
            add_name,
            renaming: None,
            choice: None,
            menu: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            root: None,
            root_error: None,
            root_request: 0,
            changing_root: false,
            mutating_account: false,
            deleting: None,
            login: None,
            editor: None,
            hooks: None,
            paste: None,
            paste_offer: None,
            checking_login: false,
            login_offer: None,
            error: None,
            _subs: subs,
        };
        if panel.models.core.read(cx).link().state == crate::dto::LinkState::Up {
            panel.load_initial(cx);
        }
        panel
    }

    fn load_initial(&mut self, cx: &mut Context<Self>) {
        self.displayed_on = Some(Attachment::capture(&self.models.host));
        self.accounts = None;
        self.blocked = None;
        self.sync = None;
        self.syncing = None;
        self.sync_note.clear();
        self.limits.clear();
        self.refreshing.clear();
        self.root = None;
        self.root_error = None;
        self.error = None;
        self.menu = None;
        self.load(cx);
        self.load_sync(cx);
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
        cx.notify();
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    fn act_on_display(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let shown = self.displayed_on.clone();
        self.act(cx, move |v, window, cx| {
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
                if v.accounts_request != request || scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(accounts) => {
                        let fresh: Vec<Account> = accounts.iter().filter(|a| !v.limits.contains_key(&a.path)).cloned().collect();
                        v.limits.retain(|path, _| accounts.iter().any(|a| a.path == *path));
                        v.accounts = Some(accounts);
                        for a in fresh {
                            v.ask_limits_on(scope.clone(), &a, false, cx);
                        }
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The accounts agents may not spawn on (`agent_blocked_accounts`).
    fn load_blocked(&mut self, cx: &mut Context<Self>) {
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
                    Ok(list) => v.blocked = Some(list),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether agents may spawn on the account; so until the list is read.
    pub fn agents_may(&self, a: &Account) -> bool {
        let key = format!("{}/{}", a.provider.key(), a.name);
        self.blocked.as_ref().is_none_or(|b| !b.contains(&key))
    }

    /// The account's switch: agents may, or may not, spawn on it. Refused
    /// while an update installs, as any change of an account is. The core
    /// answers the list as it is then.
    pub fn set_agents_may(&mut self, a: &Account, allowed: bool, cx: &mut Context<Self>) {
        self.set_access(a.provider, &a.name, allowed, cx);
    }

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

    /// A shared block can outlive the local folder or move to a name
    /// that exists only on a guest. There is no local card to clear it.
    pub(crate) fn other_blocks(&self) -> Vec<(Provider, String)> {
        let (Some(accounts), Some(blocked)) = (&self.accounts, &self.blocked) else { return Vec::new() };
        blocked
            .iter()
            .filter_map(|key| {
                let (kind, name) = key.split_once('/')?;
                let provider = Provider::ALL.into_iter().find(|p| p.key() == kind)?;
                (!accounts.iter().any(|a| a.provider == provider && a.name == name)).then(|| (provider, name.to_owned()))
            })
            .collect()
    }

    fn load_sync(&mut self, cx: &mut Context<Self>) {
        let scope = Attachment::capture(&self.models.host);
        let answer = ask::<SyncState>(&scope, cmd::SETTINGS_SYNC_STATE, json!({}));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(s) => v.sync = Some(s),
                    Err(e) => v.error = Some(e),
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

    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        cx.notify();
        if let Some((login, _)) = &self.login {
            login.update(cx, |l, cx| l.close(cx));
            return false;
        }
        if self.paste.is_some() {
            self.close_paste(window, cx);
            return false;
        }
        if self.editor.is_some() {
            self.close_editor(window, cx);
            return false;
        }
        if self.hooks.is_some() {
            self.close_hooks(window, cx);
            return false;
        }
        !(self.choice.take().is_some() || self.deleting.take().is_some() || self.menu.take().is_some() || self.renaming.take().is_some())
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(layer) = self.layer.upgrade() {
            layer.update(cx, |l, cx| l.close(cx));
        }
    }

    /// Answers `then` once `command` is done; a failure is said at the top.
    fn run(
        &mut self,
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        let Some(scope) = self.edit_scope(cx) else { return };
        let answer = scope.call(command, args);
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                match got {
                    Ok(value) => {
                        v.error = None;
                        then(v, value, cx);
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn current(&self) -> Option<Attachment> {
        self.displayed_on.clone().filter(|scope| scope.ensure_current().is_ok())
    }

    fn still_displayed_on(&self, scope: &Attachment) -> bool {
        self.current().is_some_and(|shown| shown.same(scope))
    }

    fn edit_scope(&mut self, cx: &mut Context<Self>) -> Option<Attachment> {
        if self.models.core.read(cx).link().state == crate::dto::LinkState::Up
            && let Some(scope) = self.displayed_on.as_ref().filter(|scope| self.still_displayed_on(scope))
        {
            return Some(scope.clone());
        }
        self.error = Some(Attachment::CHANGED.into());
        cx.notify();
        None
    }

    /// The name typed, made an account of the CLI chosen, and its sign-in
    /// opened over this window, as the page's store did: a fresh folder has
    /// no login, and the CLI's own login run in it is what puts one there.
    /// The account signed in is the one the core says it made, and only on
    /// the very folder it made (`Made::id`): one put in its place meanwhile,
    /// or the root led elsewhere, gets no login.
    pub fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.add_name.read(cx).value().trim().to_string();
        if name.is_empty() || self.creating || self.changing_root {
            return;
        }
        let Some(scope) = self.current() else { return };
        self.creating = true;
        cx.notify();
        let field = self.add_name.clone();
        let provider = self.add_provider;
        let answer = scope.call(cmd::CREATE_ACCOUNT, json!({ "provider": provider, "name": name }));
        // The workspace lists the accounts again itself, this window open or not.
        let answer = self.models.workspace.update(cx, |w, cx| w.accounts_changed_by(answer, cx));
        cx.spawn_in(window, async move |this, cx| {
            let got = answer.await;
            let _ = this.update_in(cx, |v, window, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.creating = false;
                match got {
                    Ok(made) => {
                        v.error = None;
                        field.update(cx, |f, cx| f.set_value("", window, cx));
                        v.load(cx);
                        match serde_json::from_value::<Made>(made) {
                            Ok(Made { account, id }) => {
                                // A new account's numbers are its own: none
                                // kept of one that had its name before.
                                v.models.status.update(cx, |s, cx| s.forget_usage(&account.path, cx));
                                v.open_login(scope, account, Some(id), window, cx);
                            }
                            Err(e) => log::warn!("accounts: the new account's answer is not one: {e}"),
                        }
                    }
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_rename(&mut self, a: Account, window: &mut Window, cx: &mut Context<Self>) {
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
        cx.subscribe_in(&field, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.commit_rename(cx);
            }
        })
        .detach();
        field.update(cx, |f, cx| f.focus(window, cx));
        self.renaming = Some(Rename { account: a, field: field.clone(), identity: None, scope });
        cx.spawn(async move |this, cx| {
            let result = named.await;
            let _ = this.update(cx, |v, cx| {
                let Some(rename) = v.renaming.as_mut().filter(|rename| rename.field == field) else { return };
                match result {
                    Ok(id) if id.path == rename.account.path => rename.identity = Some(id),
                    Ok(_) => {
                        v.renaming = None;
                        v.error = Some("The account folder has changed. Open the account again.".into());
                    }
                    Err(e) => {
                        v.renaming = None;
                        v.error = Some(e);
                    }
                }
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
                    Ok(_) => v.error = Some("The account folder has changed. Open the account again.".into()),
                    Err(e) => v.error = Some(e),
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
        self.mutation(answer, cx);
    }

    fn mutation(&mut self, answer: Answer, cx: &mut Context<Self>) {
        let Some(scope) = self.current() else { return };
        self.mutating_account = true;
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&scope) {
                    return;
                }
                v.mutating_account = false;
                v.error = result.err();
                if v.error.is_none() {
                    v.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_parent(&mut self, p: Provider, parent: Option<String>, cx: &mut Context<Self>) {
        self.menu = None;
        self.run(cmd::SET_SETTINGS_PARENT, json!({ "provider": p, "parent": parent }), cx, |v, value, _| {
            v.sync = serde_json::from_value(value).ok();
        });
    }

    pub fn set_sync_on_start(&mut self, on: bool, cx: &mut Context<Self>) {
        self.run(cmd::SET_SETTINGS_SYNC_ON_START, json!({ "on": on }), cx, |v, value, _| {
            v.sync = serde_json::from_value(value).ok();
        });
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
    pub fn login_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.login.as_ref().is_some_and(|(l, _)| l.read(cx).terminal_has_keyboard(window, cx))
    }

    fn open_editor(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.changing_root || self.mutating_account {
            return;
        }
        let Some(host) = self.current() else { return };
        let p = self.models.shell.read(cx).palette();
        let close = self.act(cx, Self::close_editor);
        self.editor = Some(cx.new(|cx| ConfigEditor::new(host, account, close, p, window, cx)));
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(|e| e.update(cx, |e, cx| e.may_close(window, cx))) {
            self.editor = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn open_hooks(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        if self.hooks.is_some() || self.changing_root || self.mutating_account {
            return;
        }
        let Some(host) = self.current() else { return };
        let p = self.models.shell.read(cx).palette();
        let close = self.act(cx, Self::close_hooks);
        self.hooks = Some(cx.new(|cx| HooksDialog::new(host, account, close, p, window, cx)));
        cx.notify();
    }

    fn close_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hooks.as_ref().is_some_and(|h| h.update(cx, |h, cx| h.may_close(window, cx))) {
            self.hooks = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn change_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                Err(e) => {
                    v.root_error = Some(e);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn can_change_root(&self, cx: &gpui::App) -> bool {
        self.native()
            && !self.changing_root
            && !self.creating
            && !self.mutating_account
            && self.editor.as_ref().is_none_or(|editor| !editor.read(cx).saving())
            && self.hooks.as_ref().is_none_or(|hooks| !hooks.read(cx).saving())
    }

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
        self.editor = None;
        self.hooks = None;
        self.menu = None;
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
                    Err(e) => v.root_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for AccountsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let tips = ui::tips_on(window);
        let close = self.act(cx, |v, window, cx| {
            if v.may_close(window, cx) {
                v.close(cx);
            }
        });
        let mut rows = Vec::new();
        if let Some(account) = &self.paste_offer {
            rows.push(self.paste_offer_row(account, &p, cx));
        }
        rows.extend(self.target_row(&p, tips, cx));
        if let Some(why) = self.offline(cx) {
            rows.push(ui::note(&p, why));
        } else {
            rows.extend([heading(&p, "Add account"), self.add_row(&p, cx)]);
            if let Some(e) = &self.error {
                let paths = self.models.host.session_paths();
                rows.push(div().child(ui::alert(&p, Tone::Trouble, paths.display_message(e).into_owned()).id("accounts-error").tip(
                    tips && paths.is_guest(),
                    &p,
                    vec![paths.full_display(e).into_owned().into()],
                )));
            }
            if self.native() {
                let other = self.other_blocks();
                if !other.is_empty() {
                    rows.push(heading(&p, "Agent blocks without a local account"));
                    rows.push(ui::note(&p, "Clearing a block lets agents use this provider and account name on every target."));
                    for (i, (provider, name)) in other.into_iter().enumerate() {
                        let key = format!("{}/{}", provider.key(), name);
                        let clear = self.act_on_display(cx, move |v, _, cx| v.set_access(provider, &name, true, cx));
                        rows.push(ui::row(
                            &p,
                            key,
                            None,
                            ui::button(&format!("accounts-unblock-{i}"), &p, "Clear block", !self.changing_root, clear),
                        ));
                    }
                }
            }
            match &self.accounts {
                None => rows.push(ui::note(&p, "Reading the accounts...")),
                Some(accounts) => {
                    for provider in Provider::ALL {
                        let mine: Vec<_> = accounts.iter().enumerate().filter(|(_, a)| a.provider == provider).collect();
                        let n = mine.len();
                        rows.push(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(u(8.))
                                .pt(u(6.))
                                .child(badge(&p, provider))
                                .child(format!("{n} {}", if n == 1 { "account" } else { "accounts" })),
                        );
                        rows.extend(mine.iter().map(|(i, a)| self.account(*i, a, &p, tips, cx)));
                        rows.push(self.shared(provider, n, &p, tips, cx));
                    }
                }
            }
            if self.native() {
                rows.push(heading(&p, "Accounts folder"));
                rows.push(self.folder(&p, tips, cx));
            } else {
                rows.push(ui::note(&p, "Sign-in and account files stay in this environment. Manage agent access on This PC."));
            }
        }
        // The menu is deferred past the scroll mask. Dismiss it when the
        // panel scrolls so it cannot stay over an unrelated row.
        let scroll = self.scroll.clone();
        let menu_open = self.menu.is_some();
        let area = div().flex_1().min_h_0().flex().flex_col().gap(u(6.)).p(u(10.)).children(rows);
        let dismiss_menu = self.act(cx, |v, _, cx| {
            v.menu = None;
            cx.notify();
        });
        let scroll_area = div()
            .id("accounts-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_scroll(move |_, window, cx| {
                if menu_open {
                    dismiss_menu(window, cx);
                }
            })
            .child(ui::scroll("accounts-scroll", &p, area).tracked(&scroll));
        let frame = ui::frame(&p, "accounts", "Accounts", u(1100.), close, scroll_area).h(u(900.)).relative().track_focus(&self.focus);
        frame
            .children(self.choice.as_ref().map(|q| self.selector_question(q, &p, cx)))
            .children(self.deleting.clone().map(|(a, id, scope)| self.question(a, id, scope, cx).render(&p, "accounts-ask")))
            .children(self.login.as_ref().map(|(login, _)| login.clone()))
            .children(self.editor.clone())
            .children(self.hooks.clone())
            .children(self.paste.clone())
    }
}

fn heading(p: &Palette, title: &'static str) -> Div {
    div().flex_none().pt(u(4.)).px(u(4.)).font_weight(FontWeight::BOLD).text_color(p.text_dim).child(title)
}

impl AccountsPanel {
    fn add_row(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let empty = self.add_name.read(cx).value().trim().is_empty();
        let chosen = self.add_provider;
        let ready = !self.creating && !self.changing_root;
        ui::card(p).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(u(8.))
                .child(ui::segmented(
                    "accounts-add-cli",
                    p,
                    Provider::ALL
                        .iter()
                        .map(|&prov| {
                            (
                                SharedString::from(prov.label()),
                                prov == chosen,
                                self.act(cx, move |v, _, cx| {
                                    v.add_provider = prov;
                                    cx.notify();
                                }),
                            )
                        })
                        .collect(),
                    ready,
                ))
                .child(div().w(u(240.)).max_w_full().child(ui::field(p, Input::new(&self.add_name).appearance(false).disabled(!ready))))
                .child(ui::note(p, format!("Created under {}/<name>. You sign in next.", provider_dir(chosen))).flex_1().min_w(u(116.)))
                .child(ui::primary(
                    "accounts-create",
                    p,
                    if self.creating { "Adding..." } else { "Add account" },
                    ready && !empty,
                    self.act_on_display(cx, |v, window, cx| v.create(window, cx)),
                )),
        )
    }

    fn account(&self, i: usize, a: &Account, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let limits = self.limits.get(&a.path);
        let refreshing = self.refreshing.contains_key(&a.path);
        let (dot, state) = match limits {
            _ if a.blocked.is_some() => (p.error, "Blocked".to_owned()),
            None | Some(LimitsState::Loading) => (p.surface, "Loading...".to_owned()),
            Some(LimitsState::Failed(_)) => (p.error, "Limits unavailable".to_owned()),
            Some(LimitsState::Got(l)) if !l.signed_in => (p.error, "Not signed in".to_owned()),
            Some(LimitsState::Got(l)) => {
                let state = [l.plan.as_deref(), l.email.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                (usage_color(p, l.worst()), state)
            }
        };
        let signed_out = matches!(limits, Some(LimitsState::Got(l)) if !l.signed_in);
        let needs_login = signed_out || a.blocked.is_some() || matches!(limits, Some(LimitsState::Failed(_)));
        let rename_row = self.renaming.as_ref().filter(|rename| rename.account.path == a.path).map(|rename| {
            div()
                .flex()
                .flex_wrap()
                .min_w_0()
                .items_center()
                .gap(u(6.))
                .child(div().w(u(200.)).max_w_full().child(ui::field(p, Input::new(&rename.field).appearance(false))))
                .child(ui::primary(
                    &format!("accounts-rename-ok-{i}"),
                    p,
                    "Rename",
                    rename.identity.is_some(),
                    self.act_on_display(cx, |v, _, cx| v.commit_rename(cx)),
                ))
                .child(ui::button(
                    &format!("accounts-rename-cancel-{i}"),
                    p,
                    "Cancel",
                    true,
                    self.act(cx, |v, _, cx| {
                        v.renaming = None;
                        cx.notify();
                    }),
                ))
        });
        let identity = div()
            .flex()
            .items_center()
            .gap(u(6.))
            .flex_1()
            .min_w(u(225.))
            .max_w_full()
            .child(ui::dot(p, dot, 10.))
            .child(badge(p, a.provider))
            .child(label(format!("account-name-{i}"), p, a.name.clone(), false, tips).font_weight(FontWeight::BOLD).max_w(u(150.)))
            .child(label(format!("account-state-{i}"), p, state, false, tips).text_color(p.text_dim).flex_1())
            .children(match limits {
                Some(LimitsState::Got(l)) if l.signed_in && a.blocked.is_none() && l.worst() >= 0.7 => {
                    Some(ui::badge(p, Some(dot), "Limit near"))
                }
                _ => None,
            });
        let enabled = !self.changing_root && !self.mutating_account;
        let paste = a.clone();
        let (rename, refresh, delete, sign_in, edit, hooks) = (a.clone(), a.clone(), a.clone(), a.clone(), a.clone(), a.clone());
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(4.))
            .children(needs_login.then(|| {
                ui::primary(
                    &format!("accounts-signin-{i}"),
                    p,
                    "Sign in",
                    enabled && self.login.is_none() && !self.checking_login,
                    self.act_on_display(cx, move |v, window, cx| v.sign_in(sign_in.clone(), window, cx)),
                )
            }))
            .child(ui::button(
                &format!("accounts-rename-{i}"),
                p,
                "Rename...",
                enabled && self.renaming.is_none(),
                self.act_on_display(cx, move |v, window, cx| v.start_rename(rename.clone(), window, cx)),
            ))
            .children((!signed_out || a.blocked.is_some()).then(|| {
                ui::button(
                    &format!("accounts-refresh-{i}"),
                    p,
                    if refreshing { "Refreshing..." } else { "Refresh" },
                    enabled && !refreshing,
                    self.act_on_display(cx, move |v, _, cx| {
                        v.load_blocked(cx);
                        v.ask_limits(&refresh, true, cx);
                    }),
                )
            }))
            .child(ui::button(
                &format!("accounts-edit-{i}"),
                p,
                "Edit settings",
                enabled,
                self.act_on_display(cx, move |v, window, cx| v.open_editor(edit.clone(), window, cx)),
            ))
            .child(ui::button(
                &format!("accounts-hooks-{i}"),
                p,
                "Hooks",
                enabled,
                self.act_on_display(cx, move |v, window, cx| v.open_hooks(hooks.clone(), window, cx)),
            ))
            .child(ui::button(
                &format!("accounts-paste-{i}"),
                p,
                "Paste from...",
                enabled,
                self.act_on_display(cx, move |v, window, cx| v.open_paste(paste.clone(), window, cx)),
            ))
            .child(
                Button::new(format!("accounts-delete-{i}"), "Delete...")
                    .danger()
                    .enabled(enabled)
                    .on_click_rc(self.act_on_display(cx, move |v, _, cx| v.ask_delete_of(delete.clone(), cx)))
                    .render(p),
            );
        let mut card = ui::card(p)
            .child(div().flex().flex_wrap().justify_between().items_center().gap(u(6.)).child(identity).child(actions))
            .children(rename_row);
        if let Some(block) = &a.blocked {
            let text = chrono::DateTime::from_timestamp_millis(block.last_seen_at_ms).map_or_else(
                || block.reason.clone(),
                |at| format!("{} Last seen {}.", block.reason, at.with_timezone(&chrono::Local).format("%b %-d, %Y at %-I:%M %p")),
            );
            card = card.child(ui::alert(p, Tone::Trouble, text));
        } else if let Some(LimitsState::Got(l)) = limits {
            if l.have_usage {
                card = card.children(l.windows.iter().enumerate().map(|(n, w)| limit_bar(p, &format!("accounts-limit-{i}-{n}"), w, tips)));
            }
            if l.signed_in {
                card = card.children(l.usage_note().map(|why| ui::note(p, why)));
            }
            card = card.children(l.refresh_error.as_ref().map(|e| ui::alert(p, Tone::Trouble, e.clone())));
        } else if let Some(LimitsState::Failed(e)) = limits {
            card = card.child(ui::alert(p, Tone::Trouble, e.clone()));
        }
        if !self.native() {
            return card;
        }
        let may = self.agents_may(a);
        let toggle = a.clone();
        card.children(matches!(limits, Some(LimitsState::Got(l)) if l.signed_in && a.blocked.is_none()).then(|| ui::fade(p))).child(
            ui::row(
                p,
                "Agents may spawn sessions on this account",
                Some(if !may && (signed_out || a.blocked.is_some()) {
                    "Allow agents on this name across all targets. Local sign-in and limits stay the same.".into()
                } else if signed_out {
                    "Sign in to let this account start sessions.".into()
                } else if cx.global::<crate::Targets>().0.len() == 1 {
                    "Off keeps helpers and leads off this account. Your own chats are unaffected.".into()
                } else {
                    "Off blocks helpers and leads on this provider and account name on every target. Your chats are unaffected.".into()
                }),
                ui::check(
                    &format!("accounts-agents-{i}"),
                    p,
                    "",
                    may && !signed_out,
                    enabled && self.blocked.is_some() && (!may || (!signed_out && a.blocked.is_none())),
                    self.act_on_display(cx, move |v, _, cx| {
                        let now = v.agents_may(&toggle);
                        v.set_agents_may(&toggle, !now, cx);
                    }),
                ),
            ),
        )
    }

    fn shared(&self, prov: Provider, count: usize, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let ready = count >= 2 && self.sync.is_some() && self.syncing.is_none() && !self.changing_root;
        let parent = self.sync.as_ref().and_then(|state| state.parent(prov)).map(str::to_owned);
        let id = format!("accounts-parent-{}", prov.key());
        let open = self.menu.as_deref() == Some(id.as_str()) && ready;
        let mut items = vec![DropItem {
            label: "No parent".into(),
            chosen: parent.is_none(),
            enabled: true,
            group: None,
            pick: self.act_on_display(cx, move |v, _, cx| v.set_parent(prov, None, cx)),
        }];
        items.extend(self.accounts.iter().flatten().filter(|a| a.provider == prov).map(|a| {
            let name = a.name.clone();
            DropItem {
                label: name.clone().into(),
                chosen: parent.as_deref() == Some(name.as_str()),
                enabled: true,
                group: None,
                pick: self.act_on_display(cx, move |v, _, cx| v.set_parent(prov, Some(name.clone()), cx)),
            }
        }));
        let face = parent.as_deref().unwrap_or("No parent");
        let toggle = id.clone();
        let syncing = self.syncing == Some(prov);
        let chooser = Dropdown {
            id,
            face: face.into(),
            open,
            enabled: ready,
            width: u(120.),
            items,
            on_toggle: self.act(cx, move |v, _, cx| {
                v.menu = if v.menu.as_deref() == Some(toggle.as_str()) { None } else { Some(toggle.clone()) };
                cx.notify();
            }),
            on_close: self.act(cx, |v, _, cx| {
                v.menu = None;
                cx.notify();
            }),
        }
        .render_fitted(p, u(280.), tips);
        let copy = match prov {
            Provider::Claude => "Copies the parent's settings.json to other Claude Code accounts. Logins stay each account's own.",
            Provider::Codex => {
                "Copies the parent's config.toml to other Codex accounts that have valid settings. Logins, trusted projects, and hooks stay each account's own."
            }
        };
        let on = self.sync.as_ref().is_some_and(|state| state.on_start);
        let controls = div()
            .flex()
            .flex_col()
            .opacity(if ready { 1. } else { 0.55 })
            .child(ui::row(
                p,
                "Copy settings from a parent account",
                Some(format!("{copy} Sync now replaces settings unique to the other accounts.").into()),
                div().flex().items_center().gap(u(6.)).child(chooser).child(ui::button(
                    &format!("accounts-sync-{}", prov.key()),
                    p,
                    if syncing { "Syncing..." } else { "Sync now" },
                    ready && parent.is_some(),
                    self.act_on_display(cx, move |v, _, cx| v.sync_now(prov, cx)),
                )),
            ))
            .child(ui::fade(p))
            .child(ui::row(
                p,
                "Copy on every start",
                Some("Applies to both providers when a parent is set.".into()),
                ui::check(
                    &format!("accounts-sync-on-start-{}", prov.key()),
                    p,
                    "",
                    on,
                    ready && parent.is_some(),
                    self.act_on_display(cx, move |v, _, cx| v.set_sync_on_start(!on, cx)),
                ),
            ));
        ui::card(p)
            .child(div().px(u(10.)).font_weight(FontWeight::BOLD).child(format!("{} · shared settings", prov.label())))
            .children((count < 2).then(|| {
                let text = if count == 1 {
                    format!("Only one {} account. Add a second account to choose a parent.", prov.label())
                } else {
                    format!("Add two {} accounts to choose a parent.", prov.label())
                };
                div().rounded(u(ui::R_WELL)).bg(p.well).shadow(ui::sunk(p)).px(u(10.)).py(u(6.)).child(ui::note(p, text))
            }))
            .child(controls)
            .children(self.sync_note.get(&prov).map(|n| ui::note(p, n.clone()).px(u(10.))))
    }

    fn folder(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let ready = self.can_change_root(cx) && !self.models.host.session_paths().is_guest();
        let path = self.root.as_ref().map_or_else(
            || if self.root_error.is_some() { "Accounts folder unavailable" } else { "Reading the accounts folder..." },
            |r| r.path.as_str(),
        );
        let paths = self.models.host.session_paths();
        ui::card(p).children(self.root_error.as_ref().map(|error| {
            ui::alert(p, Tone::Trouble, paths.display_message(error).into_owned())
                .id("accounts-root-error").tip(tips && paths.is_guest(), p, vec![paths.full_display(error).into_owned().into()])
        })).child(
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(super::path_label("accounts-root-path", p, paths, path, tips))
                        .child(ui::note(
                            p,
                            "Claude Code accounts live under anthropic/, Codex accounts under openai/. Move your account folders before changing the location. Running sessions keep their paths.",
                        )),
                )
                .child(ui::button("accounts-root-change", p, "Change...", ready, self.act(cx, Self::change_root)))
                .child(ui::button(
                    "accounts-root-default",
                    p,
                    "Default",
                    ready && self.root.as_ref().is_some_and(|r| !r.is_default),
                    self.act(cx, |v, _, cx| v.set_root(String::new(), cx)),
                )),
        )
    }
    fn question(&self, a: Account, id: Identity, scope: Attachment, cx: &Context<Self>) -> Confirm {
        Confirm {
            title: crate::target_text(scope.target(), "Delete account".into(), cx).into(),
            body: self.question_text(&a, &id, cx).into(),
            yes: "Delete".into(),
            on_yes: self.act_on_display(cx, move |v, _, cx| {
                if !v.deleting.as_ref().is_some_and(|(current, identity, _)| current == &a && identity == &id) {
                    return;
                }
                v.deleting = None;
                v.delete_on(&scope, &a, &id, cx);
            }),
            on_no: self.act(cx, |v, _, cx| {
                v.deleting = None;
                cx.notify();
            }),
        }
    }

    /// What the question says: the folder, and the chats set to the account,
    /// which have nowhere to start once it is gone.
    fn question_text(&self, a: &Account, id: &Identity, cx: &gpui::App) -> String {
        let mut text = format!(
            "Deletes the folder {} and the login stored in it. Nothing signs you out anywhere else, and nothing here can bring it back.",
            self.models.host.session_paths().full_display(&id.path)
        );
        let chats = self.models.workspace.read(cx).chats_on(a.provider.into(), &a.name);
        if !chats.is_empty() {
            const NAMED: usize = 5;
            let named: Vec<&str> = chats.iter().take(NAMED).map(String::as_str).collect();
            let more = chats.len().saturating_sub(NAMED);
            text += &format!(
                " Chats are still set to this account, and have nowhere to start until you point them at another one: {}{}.",
                named.join(", "),
                if more > 0 { format!(" and {more} more") } else { String::new() }
            );
        }
        text
    }

    /// The name field of an account to add, filled in (the driver's).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn add_field_value(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.add_name.update(cx, |f, cx| f.set_value(name.to_owned(), window, cx));
    }

    /// For the tests: whether a Refresh of the account at `path` runs.
    #[cfg(test)]
    pub fn refreshing(&self, path: &str) -> bool {
        self.refreshing.contains_key(path)
    }

    /// For the tests: the name field of an account to add.
    #[cfg(test)]
    pub fn add_field(&self) -> Entity<InputState> {
        self.add_name.clone()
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

    /// The add form open, as Add account opens it (the driver's).
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add_name.update(cx, |f, cx| f.focus(window, cx));
        cx.notify();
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
    pub fn hooks_drive(&mut self, verb: &str, rest: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if verb == "open" {
            let account = rest.parse::<usize>().ok().and_then(|i| self.accounts.as_ref()?.get(i).cloned());
            let Some(account) = account else { return false };
            self.open_hooks(account, window, cx);
            return true;
        }
        self.hooks.as_ref().is_some_and(|hooks| hooks.update(cx, |h, cx| h.drive(verb, rest, window, cx)))
    }

    #[cfg(test)]
    pub(crate) fn hooks_question(&self, cx: &gpui::App) -> Option<String> {
        self.hooks.as_ref()?.read(cx).test_question()
    }

    #[cfg(test)]
    pub(crate) fn hooks_state(&self, cx: &gpui::App) -> Option<(bool, Option<String>)> {
        self.hooks.as_ref().map(|hooks| hooks.read(cx).test_state(cx))
    }

    #[cfg(test)]
    pub(crate) fn editor_state(&self, cx: &gpui::App) -> Option<(String, bool, bool, bool)> {
        self.editor.as_ref().map(|editor| editor.read(cx).test_state(cx))
    }

    #[cfg(test)]
    pub(crate) fn rename_field(&self) -> Option<Entity<InputState>> {
        self.renaming.as_ref().map(|rename| rename.field.clone())
    }

    #[cfg(test)]
    pub(crate) fn root_state(&self, cx: &gpui::App) -> (bool, Option<&str>) {
        (self.can_change_root(cx), self.root_error.as_deref())
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn open_parent_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut row = 2 + usize::from(self.error.is_some()) + usize::from(cx.global::<crate::Targets>().0.len() > 1);
        let blocks = self.other_blocks().len();
        if blocks > 0 {
            row += 2 + blocks;
        }
        for prov in Provider::ALL {
            row += 1 + self.accounts.iter().flatten().filter(|a| a.provider == prov).count();
            if id == format!("accounts-parent-{}", prov.key()) {
                self.scroll.scroll_to_top_of_item(row);
                self.menu = Some(id.to_owned());
                cx.notify();
                return;
            }
            row += 1;
        }
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn rename_to(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = &self.renaming {
            rename.field.update(cx, |f, cx| f.set_value(name.to_owned(), window, cx));
            self.commit_rename(cx);
        }
    }

    #[cfg(luna_test)]
    pub(crate) fn account_state(&self, cx: &gpui::App) -> String {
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
        format!("target {target} accounts [{names}] rename-ready {ready}")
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

    /// What the Delete question says, while one is up.
    #[cfg(test)]
    pub fn asking_text(&self, cx: &gpui::App) -> Option<String> {
        self.deleting.as_ref().map(|(a, id, _)| self.question_text(a, id, cx))
    }

    /// The sign-in window's session and its phase, for the driver's `panels`.
    #[cfg(luna_test)]
    pub fn login_state(&self, cx: &gpui::App) -> Option<String> {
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
        }
    }
}

/// One usage window: what it is, a meter, how full, and when it resets, as
/// the clock time it falls on.
fn limit_bar(p: &Palette, id: &str, w: &super::UsageWindow, tips: bool) -> gpui::Stateful<Div> {
    let fill = usage_color(p, w.used);
    let reset = w.resets_at.as_deref().and_then(crate::panels::local_reset).map(|t| format!("Resets {t}")).unwrap_or_default();
    div()
        .id(SharedString::from(id.to_owned()))
        .flex()
        .items_center()
        .gap(u(8.))
        .px(u(4.))
        .child(label(format!("{id}-name"), p, w.label.clone(), false, tips).w(u(130.)))
        .child(ui::meter(p, Some(w.used), fill))
        .child(div().w(u(44.)).flex_none().text_right().font_weight(FontWeight::BOLD).child(format!("{}%", (w.used * 100.).round() as i32)))
        .child(label(format!("{id}-reset"), p, reset, false, tips).w(u(190.)).text_color(p.text_dim))
}

fn usage_color(p: &Palette, used: f32) -> gpui::Hsla {
    if used >= 0.9 {
        p.error
    } else if used >= 0.7 {
        p.attention
    } else {
        p.ok
    }
}

fn provider_dir(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "anthropic",
        Provider::Codex => "openai",
    }
}
