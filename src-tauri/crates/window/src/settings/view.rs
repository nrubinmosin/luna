//! The Settings panel: what it reads and writes, its list and its page's
//! frame. The pages are parts.rs and updates.rs.

use super::parts::Draw;
use super::{CliState, CliStatus, CliVersions, HelperSettings, Page, RolledBack};
use crate::accounts::{AccountsRoot, root_question};
use crate::banner;
use crate::desktop::{GsyncStatus, Pick, PickKind, cmd as desktop_cmd};
use crate::dto::{LinkState, WaitingTexts};
use crate::environments::{Environment, Store, WayIn, start_environment, way_in};
use crate::host::Attachment;
use crate::identity::{EnvironmentId, Target};
use crate::kit::{self as ui, Confirm, OnClick, Tipped, Tone};
use crate::library::Overview;
use crate::models::{Models, NewEpoch};
use crate::panels::{self, PanelLayer, Prefs, Provider, ask, cmd};
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::status::power::awake_failed;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledText, Subscription, WeakEntity, Window, div, relative,
};
use gpui_component::input::{InputEvent, InputState};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

/// Below it the list and the page take turns.
const NARROW: f32 = 800.;

/// A question the window waits on.
#[derive(Clone)]
pub(super) enum Ask {
    RollBack(Box<RollBack>),
    /// What runs the sessions, while it runs them, as the link stood at
    /// `revision`.
    Restart {
        revision: u64,
    },
    /// Another accounts folder, or Luna's `own`.
    AccountsRoot {
        own: bool,
    },
}

/// Going back to a CLI's earlier version, from the version the person saw
/// current to the one the record keeps: made only while `from` still is the
/// current one.
#[derive(Clone)]
pub(super) struct RollBack {
    place: Place,
    /// What the place was called as it was asked.
    on: String,
    provider: Provider,
    from: String,
    to: String,
    scope: Attachment,
}

/// A setting that could not be read, by what asked for it.
struct Unread {
    pages: &'static [Page],
    what: String,
    why: String,
    scope: Attachment,
}

/// Whose CLIs: This PC's, or an environment's by its ID.
pub(super) type Place = Option<String>;

/// The CLIs of an environment that is up.
pub(crate) struct GuestClis {
    scope: Attachment,
    pub clis: [CliState; 2],
}

pub(super) struct GuestTrust {
    pub scope: Attachment,
    pub roots: Option<Vec<String>>,
    pub hooks: Option<bool>,
    pub error: Option<String>,
}

pub struct SettingsPanel {
    pub(crate) models: Models,
    layer: WeakEntity<PanelLayer>,
    pub(crate) focus: FocusHandle,
    /// The page list's rows, in `Page::ALL`'s order.
    nav_focus: [FocusHandle; Page::ALL.len()],
    page: Page,
    /// In a narrow window: the page is up, not the list.
    opened: bool,
    scroll: ScrollHandle,
    pub(super) editor: Entity<InputState>,
    pub(super) editor_loaded: bool,
    /// The waiting texts as one line, between commas; not loaded until it
    /// holds them.
    pub(super) waiting_field: Entity<InputState>,
    pub(super) waiting_loaded: bool,
    pub(super) gsync: GsyncStatus,
    pub(super) gsync_busy: bool,
    /// The environments, listed beside This PC where a setting is theirs too.
    pub(crate) environments: Entity<Store>,
    /// Luna's version, as the host says it.
    pub version: Option<String>,
    pub helpers: Option<HelperSettings>,
    pub trusted: Option<Vec<String>>,
    pub(super) guest_trust: HashMap<String, GuestTrust>,
    pub(super) trust_writes: HashMap<Target, Attachment>,
    pub(super) trust_browser: Option<(String, Entity<crate::guest_folders::Browser>, Subscription)>,
    pub trust_codex_hooks: Option<bool>,
    /// Both CLIs' copy on select: `off`, `on` or `account`.
    pub copy_on_select: Option<String>,
    pub waiting: Option<WaitingTexts>,
    /// The accounts helpers may not use, as `provider/name`.
    pub(super) closed: Option<Vec<String>>,
    pub(super) accounts_root: Option<AccountsRoot>,
    pub(super) library: Option<Overview>,
    /// Another folder for either is with the core.
    pub(super) moving: bool,
    pub clis: [CliState; 2],
    pub(crate) guest_clis: HashMap<String, GuestClis>,
    /// Why the last change of a setting failed, by the page it is on.
    pub error: Option<(Page, String)>,
    failed: Vec<Unread>,
    /// Counts the changes sent and those answered (`read_settled`).
    writes: Cell<u64>,
    ask: Option<Ask>,
    _subs: Vec<Subscription>,
}

pub(super) fn slot(p: Provider) -> usize {
    match p {
        Provider::Claude => 0,
        Provider::Codex => 1,
    }
}

impl SettingsPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> SettingsPanel {
        let editor =
            cx.new(|cx| InputState::new(window, cx).placeholder(if cfg!(windows) { "notepad" } else { "e.g. code --reuse-window" }));
        let waiting_field = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. QUESTIONS:"));
        let environments = cx.new(|cx| Store::new(models.clone(), false, cx));
        let subs = vec![
            cx.observe(&environments, |v, _, cx| {
                v.refresh_guests(cx);
                cx.notify();
            }),
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.observe(&models.core, |_, _, cx| cx.notify()),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| {
                if v.version.is_none() || v.models.workspace.read(cx).settled_prefs().is_none() {
                    v.load_host(cx);
                }
                v.load_core(cx);
            }),
            // Luna's update is the status bar's (`Vitals`): the page shows it
            // as it stands there.
            cx.observe(&models.status, |_, _, cx| cx.notify()),
            cx.subscribe(&models.workspace, |v, _, status: &GsyncStatus, cx| {
                v.gsync = status.clone();
                cx.notify();
            }),
            // The window's scale is the window state's (scale.rs).
            cx.observe(&models.workspace, |_, _, cx| cx.notify()),
            cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.save_editor(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&waiting_field, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.save_waiting(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        let mut panel = SettingsPanel {
            models,
            layer,
            focus: cx.focus_handle(),
            nav_focus: Page::ALL.map(|_| cx.focus_handle()),
            page: Page::Window,
            opened: false,
            scroll: ScrollHandle::new(),
            editor,
            editor_loaded: false,
            waiting_field,
            waiting_loaded: false,
            gsync: GsyncStatus::NoNvidia,
            gsync_busy: false,
            environments,
            version: None,
            helpers: None,
            trusted: None,
            guest_trust: HashMap::new(),
            trust_writes: HashMap::new(),
            trust_browser: None,
            trust_codex_hooks: None,
            copy_on_select: None,
            waiting: None,
            closed: None,
            accounts_root: None,
            library: None,
            moving: false,
            clis: Default::default(),
            guest_clis: HashMap::new(),
            error: None,
            failed: Vec::new(),
            writes: Cell::new(0),
            ask: None,
            _subs: subs,
        };
        panel.load(cx);
        panel
    }

    pub(super) fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }

    /// Asks `command` and hands its answer to `then`; a failure is said on
    /// `page`.
    fn call<T: DeserializeOwned + 'static>(
        &self,
        page: Page,
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.call_on(&Attachment::capture(&self.models.host), page, command, args, cx, then);
    }

    fn call_on<T: DeserializeOwned + 'static>(
        &self,
        scope: &Attachment,
        page: Page,
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.writes.update(|n| n + 1);
        self.answered(scope, command, args, cx, move |v, got, _, cx| {
            v.writes.update(|n| n + 1);
            match got {
                Ok(t) => {
                    if v.error.as_ref().is_some_and(|(p, _)| *p == page) {
                        v.error = None;
                    }
                    then(v, t, cx)
                }
                Err(e) => v.error = Some((page, e)),
            }
        });
    }

    /// Asks for a setting shown on `pages`, which say so while it could not
    /// be read.
    fn read_on<T: DeserializeOwned + 'static>(
        &self,
        scope: &Attachment,
        pages: &'static [Page],
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let what = format!("{command} {args} {:?}", scope.target());
        self.answered(scope, command, args, cx, move |v, got, scope, cx| {
            v.failed.retain(|failed| failed.what != what && failed.scope.ensure_current().is_ok());
            match got {
                Ok(t) => then(v, t, cx),
                Err(why) => v.failed.push(Unread { pages, what, why, scope: scope.clone() }),
            }
        });
    }

    fn answered<T: DeserializeOwned + 'static>(
        &self,
        scope: &Attachment,
        command: &str,
        args: Value,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, String>, &Attachment, &mut Context<Self>) + 'static,
    ) {
        let scope = scope.clone();
        let answer = ask::<T>(&scope, command, args);
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_ok() {
                    then(v, got, &scope, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Every setting, as the window opens.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_host(cx);
        self.check_gsync(None, cx);
        if self.models.core.read(cx).link().state == LinkState::Up {
            self.load_core(cx);
        }
    }

    pub(super) fn check_gsync(&mut self, turn_off: Option<(String, bool)>, cx: &mut Context<Self>) {
        if self.gsync_busy {
            return;
        }
        let changing = turn_off.is_some();
        let answer = match turn_off {
            Some((profile, own)) => self.models.host.call(desktop_cmd::GSYNC_TURN_OFF, json!({ "profile": profile, "own": own })),
            None => self.models.host.call(desktop_cmd::GSYNC_STATUS, json!({})),
        };
        self.gsync_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let status = match answer.await {
                Ok(value) => serde_json::from_value(value).unwrap_or(GsyncStatus::Unreadable),
                Err(why) if changing => GsyncStatus::Unavailable { reason: format!("Luna could not turn G-SYNC off ({why}).") },
                Err(_) => GsyncStatus::Unreadable,
            };
            let _ = this.update(cx, |v, cx| {
                if status == GsyncStatus::Off {
                    v.models.workspace.update(cx, |w, cx| w.clear_gsync_offer(cx));
                }
                v.gsync = status;
                v.gsync_busy = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn load_host(&mut self, cx: &mut Context<Self>) {
        let scope = Attachment::for_target(&self.models.host);
        // Shown and changed from the workspace's (`settled_prefs`); the
        // host's are offered to it, for a start whose own ask failed.
        self.read_on(&scope, &[Page::Window, Page::Chats], cmd::WINDOW_PREFS, json!({}), cx, |v, p: Prefs, cx| {
            v.models.workspace.update(cx, |w, cx| w.offer_prefs(p, cx))
        });
        self.read_on(&scope, &[Page::Updates], cmd::APP_VERSION, json!({}), cx, |v, version: String, _| v.version = Some(version));
    }

    /// Do not bind initial reads to the missing connection before hello.
    /// Re-read on each new epoch, settings that read again among them (what
    /// came before were the defaults); writes and confirmations keep their own scope.
    fn load_core(&mut self, cx: &mut Context<Self>) {
        let scope = Attachment::capture(&self.models.host);
        self.helpers = None;
        self.trusted = None;
        self.trust_codex_hooks = None;
        self.copy_on_select = None;
        (self.waiting, self.waiting_loaded) = (None, false);
        self.closed = None;
        self.accounts_root = None;
        self.library = None;
        self.moving = false;
        self.read_on(&scope, &[Page::Trust], cmd::CODEX_TRUSTED_ROOTS, json!({}), cx, |v, r: Vec<String>, _| v.trusted = Some(r));
        self.read_on(&scope, &[Page::Trust], cmd::TRUST_CODEX_HOOKS, json!({}), cx, |v, on: bool, _| v.trust_codex_hooks = Some(on));
        self.read_changeable(&scope, cx);
        self.read_on(&scope, &[Page::Chats], cmd::WAITING_TEXTS, json!({}), cx, |v, w: WaitingTexts, _| v.waiting = Some(w));
        for p in Provider::ALL {
            self.refresh_cli_on(&scope, None, p, cx);
        }
        self.load_places(cx);
        cx.notify();
    }

    /// What a chat can change too (core mcp/settings/set.rs), beside keep-awake,
    /// which the status bar's events bring.
    fn read_changeable(&mut self, scope: &Attachment, cx: &mut Context<Self>) {
        self.read_settled(scope, &[Page::Helpers], cmd::HELPER_SETTINGS, cx, |v, h: HelperSettings| v.helpers = Some(h));
        self.read_settled(scope, &[Page::Helpers], cmd::AGENT_BLOCKED_ACCOUNTS, cx, |v, c: Vec<String>| v.closed = Some(c));
        self.read_settled(scope, &[Page::Chats], cmd::COPY_ON_SELECT, cx, |v, c: String| v.copy_on_select = Some(c));
    }

    /// Read again where a change was sent or answered meanwhile: the core does
    /// not take them in turn, and the older value must not be shown over it.
    fn read_settled<T: DeserializeOwned + 'static>(
        &self,
        scope: &Attachment,
        pages: &'static [Page],
        command: &'static str,
        cx: &mut Context<Self>,
        set: fn(&mut Self, T),
    ) {
        let (at, again) = (self.writes.get(), scope.clone());
        self.read_on(scope, pages, command, json!({}), cx, move |v, t: T, cx| {
            if v.writes.get() == at { set(v, t) } else { v.read_settled(&again, pages, command, cx, set) }
        });
    }

    /// Read again in place: what is shown stays until the answer.
    pub(crate) fn settings_changed(&mut self, cx: &mut Context<Self>) {
        if self.models.core.read(cx).link().state == LinkState::Up {
            self.read_changeable(&Attachment::capture(&self.models.host), cx);
        }
    }

    /// Where Luna keeps things, once its page is up: the library is looked
    /// through for it.
    fn load_places(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Pc || self.models.core.read(cx).link().state != LinkState::Up {
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        if self.accounts_root.is_none() {
            self.read_on(&scope, &[Page::Pc], cmd::GET_ACCOUNTS_ROOT, json!({}), cx, |v, root: AccountsRoot, _| {
                v.accounts_root = Some(root)
            });
        }
        if self.library.is_none() {
            self.read_on(&scope, &[Page::Pc], cmd::LIBRARY_OVERVIEW, json!({}), cx, |v, library: Option<Overview>, _| v.library = library);
        }
    }

    /// Try again, on what could not be read, in every place.
    fn read_again(&mut self, cx: &mut Context<Self>) {
        let failed = std::mem::take(&mut self.failed);
        let guests = self.guest_clis.iter().filter(|(_, guest)| failed.iter().any(|unread| unread.scope.same(&guest.scope)));
        let guests: Vec<_> = guests.map(|(id, guest)| (id.clone(), guest.scope.clone())).collect();
        for (id, scope) in guests {
            for p in Provider::ALL {
                self.refresh_cli_on(&scope, Some(id.clone()), p, cx);
            }
        }
        self.load_host(cx);
        if self.models.core.read(cx).link().state == LinkState::Up {
            self.load_core(cx);
        }
        cx.notify();
    }

    /// `page`, in the narrow window over the list.
    pub(crate) fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.opened = true;
        self.scroll.set_offset(Default::default());
        self.load_places(cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn page(&self) -> Page {
        self.page
    }

    /// The list's lines, for the tests.
    #[cfg(test)]
    pub(crate) fn lines(&self, cx: &App) -> Vec<String> {
        Page::ALL.map(|page| self.line(page, cx)).to_vec()
    }

    /// Why nothing the core keeps can be read or changed now.
    pub(super) fn core_says(&self, cx: &App) -> Option<String> {
        self.core_said(cx).map(|(_, text)| text)
    }

    fn core_said(&self, cx: &App) -> Option<(Tone, String)> {
        let core = self.models.core.read(cx);
        if let Some(said) = banner::said(core.link(), core.was_up()) {
            let tone = match said.tone {
                banner::Tone::Waiting => Tone::Working,
                banner::Tone::Decide => Tone::Attention,
                banner::Tone::Trouble => Tone::Trouble,
            };
            return Some((tone, said.text));
        }
        banner::settings_said(core).map(|text| (Tone::Trouble, text))
    }

    /// A setting the core keeps, while what was read of it can be trusted.
    pub(super) fn known<'a, T>(&self, value: &'a Option<T>, cx: &App) -> Option<&'a T> {
        value.as_ref().filter(|_| self.core_says(cx).is_none())
    }

    /// What stands in for a setting of this page that is not known.
    pub(super) fn not_known(&self, cx: &App) -> String {
        if self.core_says(cx).is_some() {
            "Luna does not know it now.".into()
        } else if self.unread_here().next().is_some() {
            "Luna could not read it.".into()
        } else {
            "Not read yet.".into()
        }
    }

    fn unread_here(&self) -> impl Iterator<Item = &Unread> {
        self.failed.iter().filter(|failed| failed.pages.contains(&self.page) && failed.scope.ensure_current().is_ok())
    }

    /// The same for one the window keeps itself (`prefs`).
    pub(crate) fn prefs_not_known(&self) -> &'static str {
        if self.failed.iter().any(|failed| failed.what.starts_with(cmd::WINDOW_PREFS)) {
            "Luna could not read it."
        } else {
            "Not read yet."
        }
    }

    pub(super) fn prefs<'a>(&self, cx: &'a App) -> Option<&'a Prefs> {
        self.models.workspace.read(cx).settled_prefs()
    }

    /// Nothing is over the page: its controls take the keyboard.
    pub(super) fn reachable(&self) -> bool {
        self.ask.is_none() && self.trust_browser.is_none()
    }

    /// `control` as a stop of the keyboard's, while it takes a click.
    pub(super) fn stop(&self, control: Stateful<Div>, enabled: bool) -> Stateful<Div> {
        if enabled && self.reachable() { control.focusable().tab_stop(true) } else { control }
    }

    /// What each environment that is up says of itself.
    fn refresh_guests(&mut self, cx: &mut Context<Self>) {
        self.refresh_guest_trust(cx);
        let rows = self.environments.read(cx).rows();
        let up = rows.iter().filter_map(|row| Some((row.id.clone(), Attachment::capture(&self.guest(row, cx).ok()?.host))));
        let up: HashMap<_, _> = up.collect();
        self.guest_clis.retain(|id, guest| up.get(id).is_some_and(|scope| guest.scope.same(scope)));
        for (id, scope) in up {
            if self.guest_clis.contains_key(&id) {
                continue;
            }
            self.guest_clis.insert(id.clone(), GuestClis { scope: scope.clone(), clis: Default::default() });
            for p in Provider::ALL {
                self.refresh_cli_on(&scope, Some(id.clone()), p, cx);
            }
        }
    }

    /// The CLIs of a place, while its connection is the one they were read on.
    fn clis_of(&mut self, place: &Place, scope: &Attachment) -> Option<&mut [CliState; 2]> {
        match place {
            None => Some(&mut self.clis),
            Some(id) => self.guest_clis.get_mut(id).filter(|guest| guest.scope.same(scope)).map(|guest| &mut guest.clis),
        }
    }

    fn cli_scope(&self, place: &Place) -> Option<Attachment> {
        match place {
            None => Some(Attachment::capture(&self.models.host)),
            Some(id) => self.guest_clis.get(id).map(|guest| guest.scope.clone()),
        }
    }

    /// The place whose window side `models` is.
    fn place_of(models: &Models) -> Place {
        match models.host.binding().target {
            Target::ThisPc => None,
            Target::Docker(id) => Some(id.as_str().to_owned()),
        }
    }

    /// A CLI's status and versions read again (as Settings opens, after
    /// Check, on `cli://canary`).
    pub(crate) fn refresh_cli(&mut self, models: &Models, p: Provider, cx: &mut Context<Self>) {
        let place = Self::place_of(models);
        if let Some(scope) = self.cli_scope(&place) {
            self.refresh_cli_on(&scope, place, p, cx);
        }
    }

    fn refresh_cli_on(&mut self, scope: &Attachment, place: Place, p: Provider, cx: &mut Context<Self>) {
        let Some(clis) = self.clis_of(&place, scope) else { return };
        let n = clis[slot(p)].status_read.ask();
        let (of, on) = (place.clone(), scope.clone());
        self.read_on(scope, &[Page::Updates], cmd::CLI_STATUS, json!({ "provider": p }), cx, move |v, s: Option<CliStatus>, _| {
            if let Some(c) = v.clis_of(&of, &on).map(|clis| &mut clis[slot(p)])
                && c.status_read.take(n)
            {
                c.status = s;
            }
        });
        self.read_versions(scope, place, p, cx);
    }

    /// A CLI's versions read again; an answer to an earlier read that comes
    /// back after a later one's is dropped (`Fresh`).
    fn read_versions(&mut self, scope: &Attachment, place: Place, p: Provider, cx: &mut Context<Self>) {
        let Some(clis) = self.clis_of(&place, scope) else { return };
        let n = clis[slot(p)].versions_read.ask();
        let on = scope.clone();
        self.read_on(scope, &[Page::Updates], cmd::CLI_VERSIONS, json!({ "provider": p }), cx, move |v, s: Option<CliVersions>, _| {
            if let Some(c) = v.clis_of(&place, &on).map(|clis| &mut clis[slot(p)])
                && c.versions_read.take(n)
            {
                c.versions = s;
            }
        });
    }

    /// A CLI's pass moved (`cli://status`): shown as it comes; its versions
    /// read again once it is done.
    pub(crate) fn cli_status(&mut self, models: &Models, payload: Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<CliStatus>(payload) else { return };
        let Some(p) = status.provider else { return };
        let place = Self::place_of(models);
        let Some(scope) = self.cli_scope(&place) else { return };
        let Some(c) = self.clis_of(&place, &scope).map(|clis| &mut clis[slot(p)]) else { return };
        let done = c.status.as_ref().is_some_and(CliStatus::passing) && !status.passing();
        c.status = Some(status);
        c.status_read.overtake();
        if done {
            self.read_versions(&scope, place, p, cx);
        }
        cx.notify();
    }

    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.ask.take().is_some() {
            cx.notify();
            return false;
        }
        if self.trust_browser.take().is_some() {
            cx.notify();
            return false;
        }
        true
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(layer) = self.layer.upgrade() {
            layer.update(cx, |l, cx| l.close(cx));
        }
    }

    /// A preference changed: kept at once, sent to the host to keep. Made
    /// from the workspace's as they stand (`settled_prefs`), so never over
    /// a copy older than what the import took; nothing before they settle.
    pub fn set_prefs(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let Some(mut prefs) = self.models.workspace.read(cx).settled_prefs().cloned() else { return };
        change(&mut prefs);
        if let Err(e) = self.models.host.send(cmd::SET_WINDOW_PREFS, json!({ "prefs": prefs })) {
            self.error = Some((self.page, e));
        }
        // The new-chat dialog starts from these (`Workspace::new_chat_start`).
        self.models.workspace.update(cx, |w, cx| w.take_prefs(prefs, cx));
        cx.notify();
    }

    pub(super) fn save_editor(&mut self, cx: &mut Context<Self>) {
        let value = self.editor.read(cx).value().trim().to_owned();
        if self.editor_loaded && self.models.workspace.read(cx).prefs().editor != value {
            self.set_prefs(|prefs| prefs.editor = value, cx);
        }
    }

    pub fn set_max_helpers(&mut self, n: u32, cx: &mut Context<Self>) {
        self.call(Page::Helpers, cmd::SET_MAX_HELPERS, json!({ "n": n }), cx, |v, h: HelperSettings, _| v.helpers = Some(h));
    }

    pub(super) fn set_delegate_auto_compact_tokens(&mut self, tokens: u32, cx: &mut Context<Self>) {
        self.call(Page::Helpers, cmd::SET_DELEGATE_AUTO_COMPACT_TOKENS, json!({ "tokens": tokens }), cx, |v, h: HelperSettings, _| {
            v.helpers = Some(h);
        });
    }

    pub(super) fn set_agent_settings(&mut self, on: bool, cx: &mut Context<Self>) {
        self.call(Page::Helpers, cmd::SET_AGENT_SETTINGS, json!({ "on": on }), cx, |v, h: HelperSettings, _| v.helpers = Some(h));
    }

    #[cfg(test)]
    pub fn edit_trusted(&mut self, root: String, add: bool, cx: &mut Context<Self>) {
        self.edit_trusted_on(&Attachment::capture(&self.models.host), Target::ThisPc, root, add, cx);
    }

    pub(super) fn edit_trusted_on(&mut self, scope: &Attachment, target: Target, root: String, add: bool, cx: &mut Context<Self>) {
        if scope.ensure_current().is_err() || self.trust_writes.get(&target).is_some_and(|pending| pending.same_reader(scope)) {
            return;
        }
        if let Target::Docker(id) = &target
            && !self.environments.read(cx).row(id.as_str()).is_some_and(|row| self.guest(row, cx).is_ok())
        {
            return;
        }
        self.trust_writes.insert(target.clone(), scope.clone());
        let scope = scope.clone();
        let answer = ask::<Vec<String>>(&scope, cmd::EDIT_CODEX_TRUSTED_ROOT, json!({ "root": root, "add": add }));
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                if !v.trust_writes.get(&target).is_some_and(|pending| pending.same_reader(&scope)) {
                    return;
                }
                v.trust_writes.remove(&target);
                if scope.ensure_current().is_ok() {
                    match result {
                        Ok(roots) => match &target {
                            Target::ThisPc => v.trusted = Some(roots),
                            Target::Docker(id) => {
                                if let Some(guest) = v.guest_trust.get_mut(id.as_str()) {
                                    guest.roots = Some(roots);
                                }
                            }
                        },
                        Err(why) => v.error = Some((Page::Trust, why)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The window's side of an environment that is up, or why there is none.
    pub(super) fn guest(&self, row: &Environment, cx: &App) -> Result<Models, String> {
        if let Some(doing) = self.environments.read(cx).pending(&row.id, cx) {
            return Err(doing.label().into());
        }
        let gone = "Luna has no contact with it.";
        let id = EnvironmentId::try_from(row.id.clone()).map_err(|_| gone)?;
        let guest = crate::target_models(&Target::Docker(id), cx).ok_or(gone)?;
        let link = guest.core.read(cx).link();
        if link.state == LinkState::Up && guest.host.attachment_current() {
            return Ok(guest);
        }
        Err(match link.state {
            LinkState::Stopped => "It is stopped.".into(),
            LinkState::Starting => "Connecting…".into(),
            LinkState::Mismatch => "It needs an update to connect.".into(),
            _ => gone.to_owned(),
        })
    }

    /// Start for a stopped environment, its page for one in trouble: what
    /// there is to do where a setting of its cannot be read.
    pub(super) fn way(&self, prefix: &str, row: &Environment, p: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let guest = EnvironmentId::try_from(row.id.clone()).ok().and_then(|id| crate::target_models(&Target::Docker(id), cx));
        if self.environments.read(cx).pending(&row.id, cx).is_some() {
            return None;
        }
        let name = row.name.clone();
        let way = guest.as_ref().map_or(Some(WayIn::Open), |guest| way_in(guest, cx));
        let button = match (way?, guest) {
            (WayIn::Start, Some(guest)) => {
                let start: OnClick = Rc::new(move |_, cx| start_environment(guest.clone(), cx, |_| true));
                ui::button(&format!("{prefix}-start"), p, "Start", true, start)
            }
            _ => {
                let open = self.act(cx, move |_, window, cx| {
                    let name = name.clone();
                    window.defer(cx, move |window, cx| panels::open_environment(Some(name), window, cx));
                });
                ui::button(&format!("{prefix}-open"), p, "Open", true, open)
            }
        };
        Some(self.stop(button, true))
    }

    fn refresh_guest_trust(&mut self, cx: &mut Context<Self>) {
        let rows = self.environments.read(cx).rows();
        let reads: HashMap<_, _> = rows
            .iter()
            .filter_map(|row| self.guest(row, cx).ok().map(|guest| (row.id.clone(), Attachment::capture(&guest.host))))
            .collect();
        self.guest_trust.retain(|id, current| reads.get(id).is_some_and(|scope| current.scope.same(scope)));
        if self.trust_browser.as_ref().is_some_and(|(id, _, _)| !self.guest_trust.contains_key(id)) {
            self.trust_browser = None;
        }
        for (id, scope) in reads {
            if self.guest_trust.contains_key(&id) {
                continue;
            }
            self.guest_trust.insert(id.clone(), GuestTrust { roots: None, hooks: None, error: None, scope: scope.clone() });
            cx.spawn(async move |this, cx| {
                let mut delay = Duration::from_secs(3);
                loop {
                    let (roots, hooks) = futures::join!(
                        ask::<Vec<String>>(&scope, cmd::CODEX_TRUSTED_ROOTS, json!({})),
                        ask::<bool>(&scope, cmd::TRUST_CODEX_HOOKS, json!({})),
                    );
                    let retry = this.update(cx, |v, cx| {
                        let Some(guest) = v.guest_trust.get_mut(&id).filter(|guest| guest.scope.same(&scope)) else { return false };
                        if scope.ensure_current().is_err() {
                            return false;
                        }
                        guest.error = roots.as_ref().err().or_else(|| hooks.as_ref().err()).cloned();
                        guest.roots = roots.ok();
                        guest.hooks = hooks.ok();
                        cx.notify();
                        guest.error.is_some()
                    });
                    if !matches!(retry, Ok(true)) {
                        break;
                    }
                    cx.background_executor().timer(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                    if !matches!(this.update(cx, |v, _| v.guest_trust.get(&id).is_some_and(|g| g.scope.same(&scope))), Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    pub fn set_trust_codex_hooks(&mut self, on: bool, cx: &mut Context<Self>) {
        self.call(Page::Trust, cmd::SET_TRUST_CODEX_HOOKS, json!({ "on": on }), cx, |v, on: bool, _| v.trust_codex_hooks = Some(on));
    }

    pub(super) fn set_guest_trust_codex_hooks(&mut self, id: String, scope: &Attachment, on: bool, cx: &mut Context<Self>) {
        let authority = scope.clone();
        self.call_on(scope, Page::Trust, cmd::SET_TRUST_CODEX_HOOKS, json!({ "on": on }), cx, move |v, on: bool, _| {
            if let Some(guest) = v.guest_trust.get_mut(&id).filter(|g| g.scope.same(&authority)) {
                guest.hooks = Some(on);
            }
        });
    }

    pub fn set_copy_on_select(&mut self, value: &str, cx: &mut Context<Self>) {
        self.call(Page::Chats, cmd::SET_COPY_ON_SELECT, json!({ "value": value }), cx, |v, c: String, _| v.copy_on_select = Some(c));
    }

    pub fn set_waiting(&mut self, value: WaitingTexts, cx: &mut Context<Self>) {
        self.call(Page::Chats, cmd::SET_WAITING_TEXTS, json!({ "value": value }), cx, |v, w: WaitingTexts, _| {
            // What is typed and not saved outlives the switch.
            v.waiting = Some(w);
        });
    }

    /// The field's texts, where they are not the ones kept.
    pub(super) fn waiting_typed(&self, cx: &App) -> Option<WaitingTexts> {
        let kept = self.known(&self.waiting, cx).filter(|_| self.waiting_loaded)?;
        let texts: Vec<String> =
            self.waiting_field.read(cx).value().split(',').map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect();
        (texts != kept.texts).then_some(WaitingTexts { on: kept.on, texts })
    }

    #[cfg(test)]
    pub fn type_waiting(&mut self, text: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.waiting_loaded = true;
        self.waiting_field.update(cx, |field, cx| field.set_value(text, window, cx));
    }

    #[cfg(test)]
    pub fn waiting_unsaved(&self, cx: &App) -> Option<Vec<String>> {
        self.waiting_typed(cx).map(|typed| typed.texts)
    }

    pub fn save_waiting(&mut self, cx: &mut Context<Self>) {
        if let Some(typed) = self.waiting_typed(cx) {
            self.call(Page::Chats, cmd::SET_WAITING_TEXTS, json!({ "value": typed }), cx, |v, w: WaitingTexts, _| {
                // The field shows them as they are kept.
                (v.waiting, v.waiting_loaded) = (Some(w), false);
            });
        }
    }

    /// Check: the CLI's release is looked at and, if newer, installed.
    /// What it does next comes as `cli://status`.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn check_cli(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.check_cli_of(None, p, cx);
    }

    pub(super) fn check_cli_of(&mut self, place: Place, p: Provider, cx: &mut Context<Self>) {
        let Some(scope) = self.cli_scope(&place) else { return };
        let Some(clis) = self.clis_of(&place, &scope) else { return };
        clis[slot(p)].error = None;
        let answer = scope.call(cmd::CLI_UPDATE_NOW, json!({ "provider": p }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                match got {
                    Ok(_) => v.refresh_cli_on(&scope, place, p, cx),
                    Err(e) => {
                        if let Some(clis) = v.clis_of(&place, &scope) {
                            clis[slot(p)].error = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Back to…: asks first, naming the two versions, when the record keeps
    /// a way back that nothing refuses and a current version is shown.
    pub(super) fn ask_roll_back_of(&mut self, place: Place, p: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.cli_scope(&place) else { return };
        let Some(clis) = self.clis_of(&place, &scope) else { return };
        let Some(versions) = clis[slot(p)].versions.as_ref() else { return };
        let (Some(from), Some((to, None))) = (versions.current(), versions.back_to()) else { return };
        let (from, to) = (from.version.clone(), to.to_owned());
        let row = place.as_ref().and_then(|id| self.environments.read(cx).row(id));
        let on = row.map_or("This PC", |row| row.name.as_str()).to_owned();
        self.question_up(Ask::RollBack(Box::new(RollBack { place, on, provider: p, from, to, scope })), window, cx);
    }

    /// Why Go back, asked about an environment, does nothing now: it was
    /// asked over a connection that is gone or replaced, so what the person
    /// saw may be too. The link can go before the window hears of it, so the
    /// scope is asked as well. This PC's core is always there to answer, or
    /// its link says why.
    fn no_way_back(&self, back: &RollBack, cx: &App) -> Option<String> {
        let id = back.place.as_ref()?;
        let on = &back.on;
        let environments = self.environments.read(cx);
        let Some(row) = environments.row(id) else {
            let why = if environments.is_read() {
                format!("{on} is not there any more.")
            } else {
                "Luna is reading the list of environments again.".to_owned()
            };
            return Some(format!("{why} Nothing was changed."));
        };
        if let Some(doing) = environments.pending(&row.id, cx) {
            return Some(format!("Another action on {on} is not finished: {} Nothing was changed.", doing.label()));
        }
        let mismatch = EnvironmentId::try_from(row.id.clone())
            .ok()
            .and_then(|id| crate::target_models(&Target::Docker(id), cx))
            .is_some_and(|guest| guest.core.read(cx).link().state == LinkState::Mismatch);
        if mismatch {
            return Some(format!("{on} needs an update before Luna can connect to it. Nothing was changed."));
        }
        if self.guest(row, cx).map_or(true, |guest| guest.host.binding().revision.is_none()) {
            return Some(format!("{on} has stopped or lost its connection. Nothing was changed."));
        }
        let same = self.guest_clis.get(id).is_some_and(|guest| guest.scope.same(&back.scope)) && back.scope.ensure_current().is_ok();
        (!same).then(|| {
            format!(
                "Luna has connected to {on} anew since it asked you this. Nothing was changed. Close this and choose Go back once more."
            )
        })
    }

    /// Puts a question over the page, which takes the keyboard from it.
    pub(super) fn question_up(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.ask = Some(ask);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Restart: asks first, about the core there is now.
    pub(super) fn ask_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.models.core.read(cx).link().revision;
        self.question_up(Ask::Restart { revision }, window, cx);
    }

    /// Why Restart, asked about the core at `revision`, does nothing now.
    fn no_restart(&self, revision: u64, cx: &App) -> Option<&'static str> {
        if self.models.status.read(cx).core_held() {
            Some("Luna is being updated. The update stops what runs your sessions itself, and nothing is restarted here.")
        } else if self.models.core.read(cx).link().revision != revision {
            Some("What runs your sessions has changed since you were asked, so nothing is restarted. Look at it again.")
        } else {
            None
        }
    }

    /// `settings-ask <question>`: the question its button asks. Of a CLI,
    /// `claude <environment>` asks there; of an environment that is not up,
    /// as it was asked before.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_ask(&mut self, which: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match which {
            "restart" => self.ask_restart(window, cx),
            "accounts-root" => self.question_up(Ask::AccountsRoot { own: false }, window, cx),
            _ => {
                let (cli, on) = which.split_once(' ').unwrap_or((which, ""));
                let Some(provider) = Provider::ALL.into_iter().find(|p| p.key() == cli) else { return false };
                let place = self.environments.read(cx).named(on).map(|row| row.id.clone());
                if place.is_none() && !on.is_empty() {
                    return false;
                }
                if place.is_none() || self.cli_scope(&place).is_some() {
                    self.ask_roll_back_of(place, provider, window, cx);
                } else {
                    let scope = Attachment::capture(&self.models.host);
                    let (from, to) = ("2.1.330".into(), "2.1.328".into());
                    self.question_up(Ask::RollBack(Box::new(RollBack { place, on: on.into(), provider, from, to, scope })), window, cx);
                }
            }
        }
        true
    }

    fn pick_accounts_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_place("The accounts folder", window, cx, Self::set_accounts_root);
    }

    pub(super) fn pick_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_place("The library folder", window, cx, Self::set_library);
    }

    fn pick_place(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        let scope = Attachment::capture(&self.models.host);
        let pick = Pick { kind: PickKind::Folder, title: Some(title.into()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await;
            let _ = this.update(cx, |v, cx| match result {
                _ if scope.ensure_current().is_err() => {}
                Ok(Some(path)) => then(v, path.to_string_lossy().into_owned(), cx),
                Ok(None) => {}
                Err(why) => {
                    v.error = Some((Page::Pc, why));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Another accounts folder; empty, Luna's own.
    pub(crate) fn set_accounts_root(&mut self, path: String, cx: &mut Context<Self>) {
        self.move_to(cmd::SET_ACCOUNTS_ROOT, path, cx, |v, root: AccountsRoot| v.accounts_root = Some(root));
    }

    /// Another folder for the library; empty, Luna's own.
    pub(crate) fn set_library(&mut self, path: String, cx: &mut Context<Self>) {
        self.move_to(cmd::LIBRARY_SET_SOURCE, path, cx, |v, library: Option<Overview>| v.library = library);
    }

    fn move_to<T: DeserializeOwned + 'static>(&mut self, command: &str, path: String, cx: &mut Context<Self>, then: fn(&mut Self, T)) {
        if self.moving {
            return;
        }
        self.moving = true;
        let scope = Attachment::capture(&self.models.host);
        let mut answer = scope.call(command, json!({ "path": path }));
        if command == cmd::SET_ACCOUNTS_ROOT {
            answer = self.models.workspace.update(cx, |w, cx| w.accounts_changed_by(answer, cx));
        }
        cx.spawn(async move |this, cx| {
            let got = answer.await.and_then(|value| serde_json::from_value::<T>(value).map_err(|e| e.to_string()));
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() {
                    return;
                }
                v.moving = false;
                v.error = v.error.take().filter(|(page, _)| *page != Page::Pc);
                match got {
                    Ok(t) => then(v, t),
                    Err(why) => v.error = Some((Page::Pc, why)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The rollback itself, `from` being the version that was current when
    /// it was asked for. The core makes it only while that still is, and says
    /// so when it is not: the versions are read again then, and again after
    /// it went through.
    fn roll_back(&mut self, scope: Attachment, place: Place, p: Provider, from: String, cx: &mut Context<Self>) {
        let Some(clis) = self.clis_of(&place, &scope) else { return };
        clis[slot(p)].rolled = None;
        clis[slot(p)].rolling = true;
        let answer = ask::<RolledBack>(&scope, cmd::CLI_ROLL_BACK, json!({ "provider": p, "from": from }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                let moved = match &got {
                    Ok(_) => true,
                    Err(e) => e.contains("look again"),
                };
                let Some(clis) = v.clis_of(&place, &scope) else { return };
                clis[slot(p)].rolling = false;
                clis[slot(p)].rolled = Some(got);
                if moved {
                    v.refresh_cli_on(&scope, place, p, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Check for Luna's own update: the status bar's check, so the chip and
    /// the page say the same.
    pub fn check_update(&mut self, cx: &mut Context<Self>) {
        self.models.status.update(cx, |v, cx| v.check(true, cx));
    }

    /// Update...: the status bar's confirmation, the one every install of
    /// Luna's goes through (`Vitals::open_update`), so the install freezes
    /// the chat list, stops the sessions where the core changes and saves
    /// before it starts, as from the chip. The panel goes so that the
    /// confirmation, and what the install says next, are not under it.
    pub fn open_update(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.models.status.update(cx, |v, cx| {
            if v.popover() != Some(crate::status::Popover::Update) {
                v.open_update(cx);
            }
        });
    }

    /// `trust-folder <environment>`: Add a folder… of its trusted folders.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_trust_folder(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let row = self.environments.read(cx).rows().iter().find(|row| row.name == name);
        let Some(id) = row.and_then(|row| EnvironmentId::try_from(row.id.clone()).ok()) else { return false };
        self.pick_trusted_folder(Target::Docker(id), window, cx);
        true
    }

    pub(super) fn pick_trusted_folder(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Target::Docker(id) = &target {
            let Some(row) = self.environments.read(cx).row(id.as_str()) else { return };
            let Ok(guest) = self.guest(row, cx) else { return };
            let id = row.id.clone();
            let scope = Attachment::capture(&guest.host);
            let browser = cx.new(|cx| crate::guest_folders::Browser::new(guest, crate::SessionPaths::PROJECTS, window, cx));
            browser.update(cx, |picker, cx| picker.focus_path(window, cx));
            let sub = cx.subscribe(&browser, move |v, _, picked: &crate::guest_folders::Picked, cx| {
                v.trust_browser = None;
                v.add_trusted(&scope, target.clone(), &picked.0, cx);
                cx.notify();
            });
            self.trust_browser = Some((id, browser, sub));
            cx.notify();
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        let pick =
            Pick { kind: PickKind::Folder, title: Some("A folder whose projects Codex trusts".into()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| match picked.await {
            Ok(Some(path)) => {
                let _ = this.update(cx, |v, cx| v.add_trusted(&scope, Target::ThisPc, &path.to_string_lossy(), cx));
            }
            Ok(None) => {}
            Err(e) => log::warn!("folder picker: {e}"),
        })
        .detach();
    }

    fn add_trusted(&mut self, scope: &Attachment, target: Target, path: &str, cx: &mut Context<Self>) {
        self.edit_trusted_on(scope, target, scope.session_paths().expand(path).into_owned(), true, cx);
    }

    fn yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.ask.take() {
            // It says why instead, where it came to that as it was clicked.
            Some(Ask::RollBack(back)) if self.no_way_back(&back, cx).is_some() => self.ask = Some(Ask::RollBack(back)),
            Some(Ask::RollBack(back)) => self.roll_back(back.scope, back.place, back.provider, back.from, cx),
            Some(Ask::Restart { revision }) if self.no_restart(revision, cx).is_some() => self.ask = Some(Ask::Restart { revision }),
            Some(Ask::Restart { revision }) => self.models.restart_core_at(revision, cx),
            Some(Ask::AccountsRoot { own: true }) => self.set_accounts_root(String::new(), cx),
            Some(Ask::AccountsRoot { own: false }) => self.pick_accounts_root(window, cx),
            None => {}
        }
        cx.notify();
    }

    fn question(&self, ask: &Ask, cx: &Context<Self>) -> Confirm {
        let (title, body, yes, danger) = match ask {
            Ask::RollBack(back) => {
                let RollBack { on, provider, from, to, .. } = &**back;
                let title = format!("Go back to {} {to}?", provider.label());
                if let Some(why) = self.no_way_back(back, cx) {
                    return self.notice(title, why, cx);
                }
                let body = format!(
                    "On {on}. Sessions already running keep the version they run; the next ones start on {to}. {from} is not installed again. When a \
                     newer one is out, Luna takes that."
                );
                (title, body, "Go back", false)
            }
            Ask::Restart { revision } => {
                let title = "Restart what runs your sessions?".into();
                if let Some(why) = self.no_restart(*revision, cx) {
                    return self.notice(title, why, cx);
                }
                (title, self.restart_text(cx), "Restart", true)
            }
            Ask::AccountsRoot { own } => {
                let (title, body, yes) = root_question(*own, self.accounts_root.as_ref());
                (title.into(), body, yes, false)
            }
        };
        Confirm {
            title: title.into(),
            body: body.into(),
            yes: yes.into(),
            danger,
            on_yes: Some(self.act(cx, |v, window, cx| v.yes(window, cx))),
            on_no: self.no(cx),
        }
    }

    fn no(&self, cx: &Context<Self>) -> OnClick {
        self.act(cx, |v, _, cx| {
            v.ask = None;
            cx.notify();
        })
    }

    /// A question there is nothing left to say yes to: `why`, and a way out.
    fn notice(&self, title: String, why: impl Into<SharedString>, cx: &Context<Self>) -> Confirm {
        Confirm { title: title.into(), body: why.into(), yes: Default::default(), danger: false, on_yes: None, on_no: self.no(cx) }
    }

    // ------------------------------------------------------------- drawing

    fn list(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let p = d.p;
        let mut col = div().size_full().flex().flex_col().py(u(4.));
        for (page, focus) in Page::ALL.into_iter().zip(&self.nav_focus) {
            let chosen = page == self.page && !(d.narrow && !self.opened);
            let line = self.line(page, cx);
            let marked = page == Page::Updates && self.updates_marked(cx);
            let title = div()
                .flex()
                .items_center()
                .gap(u(6.))
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(page.title()))
                .children(marked.then(|| ui::badge(p, Some(p.attention), "!")));
            let under = div().truncate().font_weight(FontWeight::NORMAL).when(!chosen, |d| d.text_color(p.text_dim)).child(line.clone());
            let id = format!("settings-page-{}", page.key());
            let selector = id.clone();
            col = col.child(
                ui::list::row_for(p, chosen, focus)
                    .h(u(41.))
                    .child(div().relative().flex_1().min_w_0().flex().flex_col().child(title).child(under))
                    .id(SharedString::from(id))
                    .selector(move || selector.clone())
                    .track_focus(&focus.clone().tab_stop(self.reachable()))
                    .tip(d.tips, p, vec![page.title().into(), line.into()])
                    .on_click(cx.listener(move |v, _, _, cx| v.show(page, cx))),
            );
        }
        let list = ui::inset(p, ui::scroll("settings-list", p, col)).flex_none();
        if d.narrow { list.w_full() } else { list.w(u(278.)) }
    }

    fn head(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let back = d.narrow.then(|| {
            let list = self.act(cx, |v, _, cx| {
                v.opened = false;
                cx.notify();
            });
            self.stop(ui::button("settings-back", d.p, "‹ List", true, list), true)
        });
        let title = div().flex_1().min_w_0().truncate().text_size(u(14.)).font_weight(FontWeight::BOLD).child(self.page.title());
        let check = (self.page == Page::Updates).then(|| {
            let what = ui::note(d.p, "Also installs the CLIs' updates.").selector(|| "settings-check-all-says".into());
            div().flex().flex_none().items_center().gap(u(8.)).child(what).child(self.check_all_button(d, cx))
        });
        div().flex().flex_none().items_center().gap(u(8.)).min_h(u(26.)).children(back).child(title).children(check)
    }

    /// What is in the way of the page's settings, over them.
    fn alerts(&self, d: &Draw<'_>, cx: &Context<Self>) -> Vec<Div> {
        let mut all = Vec::new();
        if self.page.of_core()
            && let Some((tone, text)) = self.core_said(cx)
        {
            let core = self.models.core.read(cx);
            let opens = banner::said(core.link(), core.was_up()).is_none() && banner::settings_opens(&self.models, cx);
            let open = self.act(cx, |v, _, cx| v.models.open_unread_settings(cx));
            let open = ui::Button::new("settings-core-open", "Open the file").small().on_click_rc(open).render(d.p);
            let words = div().flex_1().min_w(u(200.)).child(text);
            let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words);
            let line = line.children(opens.then(|| self.stop(open, true)));
            all.push(ui::alert_content(d.p, tone, line).selector(|| "settings-core".into()));
        }
        let mut why: Vec<&str> = self.unread_here().map(|failed| failed.why.trim_end_matches('.')).collect();
        why.dedup();
        if !why.is_empty() {
            let again = self.act(cx, |v, _, cx| v.read_again(cx));
            let again = ui::Button::new("settings-read-again", "Try again").small().on_click_rc(again).render(d.p);
            let words = div().flex_1().min_w(u(200.)).child(format!("Luna could not read all of this: {}.", why.join(". ")));
            let line = div().flex().flex_wrap().items_center().gap(u(8.)).child(words).child(self.stop(again, true));
            all.push(ui::alert_content(d.p, Tone::Trouble, line).selector(|| "settings-unread".into()));
        }
        if self.page == Page::Pc
            && let Some(why) = self.models.status.read(cx).awake_failed()
        {
            all.push(ui::alert(d.p, Tone::Trouble, awake_failed(why)).selector(|| "settings-awake-failed".into()));
        }
        if let Some((_, why)) = self.error.as_ref().filter(|(page, _)| *page == self.page) {
            all.push(ui::alert(d.p, Tone::Trouble, why.clone()).selector(|| "settings-error".into()));
        }
        all
    }

    fn page_up(&self, d: &Draw<'_>, cx: &Context<Self>) -> Div {
        let parts = match self.page {
            Page::Window => self.window_page(d, cx),
            Page::Chats => self.chats_page(d, cx),
            Page::Helpers => self.helpers_page(d, cx),
            Page::Trust => self.trust_page(d, cx),
            Page::Pc => self.pc_page(d, cx),
            Page::Updates => self.updates_page(d, cx),
        };
        let area = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(u(8.))
            .px(u(4.))
            .pb(u(4.))
            .child(self.head(d, cx))
            .children(self.alerts(d, cx).into_iter().map(|alert| alert.flex_none()))
            .children(parts);
        div().flex_1().min_w_0().min_h_0().child(ui::scroll("settings-scroll", d.p, area).tracked(&self.scroll))
    }

    /// For the tests: the question up, its title and what it says.
    #[cfg(test)]
    pub fn asking(&self, cx: &mut Context<Self>) -> Option<(String, String)> {
        let ask = self.ask.clone()?;
        let question = self.question(&ask, cx);
        Some((question.title.to_string(), question.body.to_string()))
    }

    /// The question answered yes, as its button does.
    #[cfg(test)]
    pub fn answer_yes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.yes(window, cx);
    }

    /// The question's Cancel.
    #[cfg(test)]
    pub fn answer_no(&mut self, cx: &mut Context<Self>) {
        self.ask = None;
        cx.notify();
    }
}

/// `text`, what stands between `**` in bold.
pub(super) fn words(p: &Palette, text: &str) -> StyledText {
    ui::bold(text, p.text)
}

/// The sentence at the top of a page.
pub(super) fn sentence(p: &Palette, narrow: bool, text: &str) -> Div {
    div()
        .flex_none()
        .selector(|| "settings-say".into())
        .text_size(u(if narrow { 14. } else { 15. }))
        .line_height(relative(1.45))
        .child(ui::bold(text, p.accent()))
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderSettings);
        if !self.editor_loaded
            && let Some(prefs) = self.models.workspace.read(cx).settled_prefs()
        {
            let value = prefs.editor.clone();
            self.editor_loaded = true;
            self.editor.update(cx, |field, cx| field.set_value(value, window, cx));
        }
        if let Some(waiting) = self.waiting.as_ref().filter(|_| !self.waiting_loaded) {
            let value = waiting.texts.join(", ");
            self.waiting_loaded = true;
            self.waiting_field.update(cx, |field, cx| field.set_value(value, window, cx));
        }
        let p = self.models.shell.read(cx).palette();
        let d = Draw { p: &p, tips: ui::tips_on(window), narrow: scale::width(window) < NARROW };
        let close = self.act(cx, |v, _, cx| {
            if v.may_close(cx) {
                v.close(cx);
            }
        });
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .p(u(if d.narrow { 8. } else { 10. }))
            .gap(u(10.))
            .when(!d.narrow || !self.opened, |body| body.child(self.list(&d, cx)))
            .when(!d.narrow || self.opened, |body| body.child(self.page_up(&d, cx)));
        ui::frame(&p, "settings", "Settings", u(1240.), close, body)
            .h(u(1080.))
            .relative()
            .track_focus(&self.focus)
            .children(self.ask.as_ref().map(|ask| self.question(ask, cx).render(&p, "settings-ask")))
            .children(self.browser(&p, cx))
    }
}

/// The panel's text for a CLI, for the tests.
#[cfg(test)]
pub fn cli_line(panel: &SettingsPanel, p: Provider) -> Option<String> {
    panel.clis[slot(p)].status.as_ref().map(CliStatus::line)
}
