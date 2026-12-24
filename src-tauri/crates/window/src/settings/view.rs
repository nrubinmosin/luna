//! The settings window's view, and what each of its rows asks of the host.

use super::{COPY_ON_SELECT, CliState, CliStatus, CliVersions, HelperSettings, Page, RolledBack};
use crate::desktop::{GsyncStatus, Pick, PickKind, cmd as desktop_cmd};
use crate::dto::LinkState;
use crate::environments::{Environment, Store, WayIn, start_environment, way_in};
use crate::host::Attachment;
use crate::identity::{EnvironmentId, Target};
use crate::kit::{self as ui, Confirm, OnClick, Tipped, Tone};
use crate::models::{Models, NewEpoch};
use crate::motion;
use crate::panels::{self, NewChatStart, PanelLayer, Prefs, Provider, ask, cmd};
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::status::Update;
use crate::theme::Palette;
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// A question the window waits on.
#[derive(Clone)]
enum Ask {
    /// A CLI's rollback, from the version the person saw current to the one
    /// the record keeps: made only while `from` still is the current one.
    RollBack { place: Place, provider: Provider, from: String, to: String, scope: Attachment },
}

/// Whose CLIs: This PC's, or an environment's by its ID.
type Place = Option<String>;

/// The CLIs of an environment that is up.
struct GuestClis {
    scope: Attachment,
    clis: [CliState; 2],
}

struct GuestTrust {
    scope: Attachment,
    roots: Option<Vec<String>>,
    hooks: Option<bool>,
    error: Option<String>,
}

pub struct SettingsPanel {
    models: Models,
    layer: WeakEntity<PanelLayer>,
    pub(crate) focus: FocusHandle,
    /// The page list's rows, in `Page::ALL`'s order.
    nav_focus: [FocusHandle; Page::ALL.len()],
    scroll: ScrollHandle,
    jump: Option<Jump>,
    editor: Entity<InputState>,
    editor_loaded: bool,
    gsync: GsyncStatus,
    gsync_busy: bool,
    /// The environments, listed beside This PC where a setting is theirs too.
    pub(crate) environments: Entity<Store>,
    /// Luna's version, as the host says it.
    pub version: Option<String>,
    pub helpers: Option<HelperSettings>,
    pub trusted: Option<Vec<String>>,
    guest_trust: HashMap<String, GuestTrust>,
    trust_writes: HashMap<Target, Attachment>,
    trust_browser: Option<(String, Entity<crate::guest_folders::Browser>, Subscription)>,
    /// Claude Code's copy-on-select: `off`, `on` or `account`.
    pub trust_codex_hooks: Option<bool>,
    pub copy_on_select: Option<String>,
    pub clis: [CliState; 2],
    guest_clis: HashMap<String, GuestClis>,
    /// Why the last change of a setting failed, by the page it is on.
    pub error: Option<(Page, String)>,
    ask: Option<Ask>,
    _subs: Vec<Subscription>,
}

struct Jump {
    page: Page,
    from: Pixels,
    started: Instant,
}

const JUMP_TIME: Duration = Duration::from_millis(350);
const COMPACT_BELOW: f32 = 900.;

fn group(p: &Palette, title: &'static str) -> Div {
    div().flex().items_center().gap(u(8.)).px(u(10.)).pt(u(8.)).text_color(p.muted()).font_weight(FontWeight::BOLD).child(title)
}

fn note(p: &Palette, text: &'static str) -> Div {
    ui::note(p, text).mx(u(10.)).px(u(8.)).py(u(4.)).rounded(u(ui::R_WELL)).bg(p.well)
}

fn slot(p: Provider) -> usize {
    match p {
        Provider::Claude => 0,
        Provider::Codex => 1,
    }
}

impl SettingsPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> SettingsPanel {
        let editor =
            cx.new(|cx| InputState::new(window, cx).placeholder(if cfg!(windows) { "notepad" } else { "e.g. code --reuse-window" }));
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
        ];
        let mut panel = SettingsPanel {
            models,
            layer,
            focus: cx.focus_handle(),
            nav_focus: Page::ALL.map(|page| cx.focus_handle().tab_index(page as isize).tab_stop(true)),
            scroll: ScrollHandle::new(),
            jump: None,
            editor,
            editor_loaded: false,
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
            clis: Default::default(),
            guest_clis: HashMap::new(),
            error: None,
            ask: None,
            _subs: subs,
        };
        panel.load(cx);
        panel
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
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
        let scope = scope.clone();
        let answer = ask::<T>(&scope, command, args);
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() {
                    return;
                }
                match got {
                    Ok(t) => {
                        if v.error.as_ref().is_some_and(|(p, _)| *p == page) {
                            v.error = None;
                        }
                        then(v, t, cx)
                    }
                    Err(e) => v.error = Some((page, e)),
                }
                cx.notify();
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

    fn check_gsync(&mut self, turn_off: Option<(String, bool)>, cx: &mut Context<Self>) {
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
        self.call_on(&scope, Page::General, cmd::WINDOW_PREFS, json!({}), cx, |v, p: Prefs, cx| {
            v.models.workspace.update(cx, |w, cx| w.offer_prefs(p, cx))
        });
        self.call_on(&scope, Page::Updates, cmd::APP_VERSION, json!({}), cx, |v, version: String, _| v.version = Some(version));
    }

    /// Do not bind initial reads to the missing connection before hello.
    /// Re-read on each new epoch; writes and confirmations keep their own scope.
    fn load_core(&mut self, cx: &mut Context<Self>) {
        let scope = Attachment::capture(&self.models.host);
        self.helpers = None;
        self.trusted = None;
        self.trust_codex_hooks = None;
        self.copy_on_select = None;
        self.call_on(&scope, Page::Agents, cmd::HELPER_SETTINGS, json!({}), cx, |v, h: HelperSettings, _| v.helpers = Some(h));
        self.call_on(&scope, Page::Agents, cmd::CODEX_TRUSTED_ROOTS, json!({}), cx, |v, r: Vec<String>, _| v.trusted = Some(r));
        self.call_on(&scope, Page::Agents, cmd::TRUST_CODEX_HOOKS, json!({}), cx, |v, on: bool, _| v.trust_codex_hooks = Some(on));
        self.call_on(&scope, Page::Chats, cmd::COPY_ON_SELECT, json!({}), cx, |v, c: String, _| v.copy_on_select = Some(c));
        for p in Provider::ALL {
            self.refresh_cli_on(&scope, None, p, cx);
        }
        cx.notify();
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

    /// A CLI's status and versions read again (as Settings opens, after Check
    /// now, on `cli://canary`).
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
        self.call_on(scope, Page::Updates, cmd::CLI_STATUS, json!({ "provider": p }), cx, move |v, s: Option<CliStatus>, _| {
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
        self.call_on(scope, Page::Updates, cmd::CLI_VERSIONS, json!({ "provider": p }), cx, move |v, s: Option<CliVersions>, _| {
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

    /// The driver takes the same jump without waiting for animation frames.
    pub(crate) fn jump_to(&mut self, page: Page, animate: bool, cx: &mut Context<Self>) {
        let index = page as usize;
        if animate && !motion::still(cx) && self.scroll.bounds_for_item(index).is_some() {
            self.jump = Some(Jump { page, from: self.scroll.offset().y, started: Instant::now() });
        } else {
            self.jump = None;
            self.scroll.scroll_to_top_of_item(index);
        }
        cx.notify();
    }

    fn advance_jump(&mut self, window: &Window, cx: &App) {
        let Some(jump) = &self.jump else { return };
        let Some(bounds) = self.scroll.bounds_for_item(jump.page as usize) else {
            self.jump = None;
            return;
        };
        let end = (self.scroll.bounds().top() - bounds.top()).clamp(-self.scroll.max_offset().y, px(0.));
        let t = jump.started.elapsed().as_secs_f32() / JUMP_TIME.as_secs_f32();
        if t >= 1. || motion::still(cx) {
            // Let the layout resolve the final position, even on a resize.
            self.scroll.scroll_to_top_of_item(jump.page as usize);
            self.jump = None;
        } else {
            let y = jump.from + (end - jump.from) * motion::EASE_OUT.at(t);
            self.scroll.set_offset(point(px(0.), y));
            window.request_animation_frame();
        }
    }

    fn section_at(scroll: &ScrollHandle) -> Page {
        let moved = -scroll.offset().y;
        let limit = scroll.max_offset().y;
        if limit > px(0.) && moved >= limit - px(2.) {
            return Page::Updates;
        }
        let edge = scroll.bounds().top() + moved + u(24.);
        Page::ALL
            .into_iter()
            .rev()
            .find(|&page| scroll.bounds_for_item(page as usize).is_some_and(|b| b.top() <= edge))
            .unwrap_or(Page::General)
    }

    #[cfg(test)]
    pub(crate) fn visible_section(&self) -> Page {
        Self::section_at(&self.scroll)
    }

    /// A preference changed: kept at once, sent to the host to keep. Made
    /// from the workspace's as they stand (`settled_prefs`), so never over
    /// a copy older than what the import took; nothing before they settle.
    pub fn set_prefs(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Context<Self>) {
        let Some(mut prefs) = self.models.workspace.read(cx).settled_prefs().cloned() else { return };
        change(&mut prefs);
        if let Err(e) = self.models.host.send(cmd::SET_WINDOW_PREFS, json!({ "prefs": prefs })) {
            self.error = Some((Page::General, e));
        }
        // The new-chat dialog starts from these (`Workspace::new_chat_start`).
        self.models.workspace.update(cx, |w, cx| w.take_prefs(prefs, cx));
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
        let value = self.editor.read(cx).value().trim().to_owned();
        if self.editor_loaded && self.models.workspace.read(cx).prefs().editor != value {
            self.set_prefs(|prefs| prefs.editor = value, cx);
        }
    }

    pub fn set_max_helpers(&mut self, n: u32, cx: &mut Context<Self>) {
        self.call(Page::Agents, cmd::SET_MAX_HELPERS, json!({ "n": n }), cx, |v, h: HelperSettings, _| v.helpers = Some(h));
    }

    fn set_delegate_auto_compact_tokens(&mut self, tokens: u32, cx: &mut Context<Self>) {
        self.call(Page::Agents, cmd::SET_DELEGATE_AUTO_COMPACT_TOKENS, json!({ "tokens": tokens }), cx, |v, h: HelperSettings, _| {
            v.helpers = Some(h);
        });
    }

    #[cfg(test)]
    pub fn edit_trusted(&mut self, root: String, add: bool, cx: &mut Context<Self>) {
        self.edit_trusted_on(&Attachment::capture(&self.models.host), Target::ThisPc, root, add, cx);
    }

    fn edit_trusted_on(&mut self, scope: &Attachment, target: Target, root: String, add: bool, cx: &mut Context<Self>) {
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
                        Err(why) => v.error = Some((Page::Agents, why)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The window's side of an environment that is up, or why there is none.
    fn guest(&self, row: &Environment, cx: &App) -> Result<Models, String> {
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
    fn way(&self, prefix: &str, row: &Environment, p: &Palette, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        let guest = EnvironmentId::try_from(row.id.clone()).ok().and_then(|id| crate::target_models(&Target::Docker(id), cx));
        if self.environments.read(cx).pending(&row.id, cx).is_some() {
            return None;
        }
        let name = row.name.clone();
        let way = guest.as_ref().map_or(Some(WayIn::Open), |guest| way_in(guest, cx));
        Some(match (way?, guest) {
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
        })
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
        self.call(Page::Agents, cmd::SET_TRUST_CODEX_HOOKS, json!({ "on": on }), cx, |v, on: bool, _| v.trust_codex_hooks = Some(on));
    }

    fn set_guest_trust_codex_hooks(&mut self, id: String, scope: &Attachment, on: bool, cx: &mut Context<Self>) {
        let authority = scope.clone();
        self.call_on(scope, Page::Agents, cmd::SET_TRUST_CODEX_HOOKS, json!({ "on": on }), cx, move |v, on: bool, _| {
            if let Some(guest) = v.guest_trust.get_mut(&id).filter(|g| g.scope.same(&authority)) {
                guest.hooks = Some(on);
            }
        });
    }

    pub fn set_copy_on_select(&mut self, value: &str, cx: &mut Context<Self>) {
        self.call(Page::Chats, cmd::SET_COPY_ON_SELECT, json!({ "value": value }), cx, |v, c: String, _| v.copy_on_select = Some(c));
    }

    /// Check now: the CLI's release is looked at and, if newer, installed.
    /// What it does next comes as `cli://status`.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub fn check_cli(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.check_cli_of(None, p, cx);
    }

    fn check_cli_of(&mut self, place: Place, p: Provider, cx: &mut Context<Self>) {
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

    /// Roll back: asks first, naming the two versions, when the record keeps
    /// a way back that nothing refuses and a current version is shown.
    #[cfg(test)]
    pub fn ask_roll_back(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.ask_roll_back_of(None, p, cx);
    }

    fn ask_roll_back_of(&mut self, place: Place, p: Provider, cx: &mut Context<Self>) {
        let Some(scope) = self.cli_scope(&place) else { return };
        let Some(clis) = self.clis_of(&place, &scope) else { return };
        let Some(versions) = clis[slot(p)].versions.as_ref().filter(|v| v.roll_back_offer().2) else { return };
        let (Some(from), Some(back)) = (versions.current(), versions.way_back.as_ref()) else { return };
        let (from, to) = (from.version.clone(), back.version.clone());
        self.ask = Some(Ask::RollBack { place, provider: p, from, to, scope });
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

    /// `trust-folder <environment>`: Add folder... of its trusted folders.
    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_trust_folder(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let row = self.environments.read(cx).rows().iter().find(|row| row.name == name);
        let Some(id) = row.and_then(|row| EnvironmentId::try_from(row.id.clone()).ok()) else { return false };
        self.pick_trusted_folder(Target::Docker(id), window, cx);
        true
    }

    fn pick_trusted_folder(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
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

    fn yes(&mut self, cx: &mut Context<Self>) {
        match self.ask.take() {
            Some(Ask::RollBack { place, provider, from, scope, .. }) => self.roll_back(scope, place, provider, from, cx),
            None => {}
        }
        cx.notify();
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _activity = crate::diagnostics::doing(crate::diagnostics::Activity::RenderSettings);
        self.advance_jump(window, cx);
        if !self.editor_loaded
            && let Some(prefs) = self.models.workspace.read(cx).settled_prefs()
        {
            let value = prefs.editor.clone();
            self.editor_loaded = true;
            self.editor.update(cx, |field, cx| field.set_value(value, window, cx));
        }
        let p = self.models.shell.read(cx).palette();
        let tips = ui::tips_on(window);
        let width = scale::width(window);
        let compact = width < COMPACT_BELOW;
        let selected = self.jump.as_ref().map_or_else(|| Self::section_at(&self.scroll), |jump| jump.page);
        let close = self.act(cx, |v, _, cx| {
            if v.may_close(cx) {
                v.close(cx);
            }
        });
        let nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(u(if compact { 112. } else { 176. }))
            .py(u(4.))
            .bg(p.ground)
            .rounded(u(ui::R_CARD))
            .shadow(ui::sunk_deep(&p))
            .tab_group()
            .child(div().px(u(12.)).py(u(4.)).text_color(p.muted()).font_weight(FontWeight::BOLD).child("Jump to"))
            .children(Page::ALL.into_iter().zip(&self.nav_focus).map(|(page, focus)| {
                let chosen = page == selected;
                let id = format!("settings-page-{}", page.key());
                let selector = id.clone();
                ui::list::label_row_for(&p, chosen, focus, page.title())
                    .id(SharedString::from(id))
                    .selector(move || selector.clone())
                    .track_focus(focus)
                    .on_click(cx.listener(move |v, _, _, cx| v.jump_to(page, true, cx)))
            }));
        let cards = Page::ALL.map(|page| {
            let content = match page {
                Page::General => self.general(&p, tips, width, cx),
                Page::Chats => self.chats(&p, tips, cx),
                Page::Agents => self.agents(&p, tips, cx),
                Page::Updates => self.updates(&p, tips, cx),
            };
            let error = self.error.as_ref().filter(|(on, _)| *on == page).map(|(_, e)| ui::alert(&p, Tone::Trouble, e.clone()));
            ui::card(&p)
                .debug_selector(move || format!("settings-section-{}", page.key()))
                .child(div().px(u(10.)).pt(u(2.)).font_weight(FontWeight::BOLD).text_size(u(14.)).child(page.title()))
                .children(error)
                .child(content)
        });
        let handle = self.scroll.clone();
        let follow = self.jump.is_none();
        let cancel_jump = |v: &mut Self, cx: &mut Context<Self>| {
            if v.jump.take().is_some() {
                cx.notify();
            }
        };
        let column = div()
            .flex()
            .flex_col()
            .size_full()
            .gap(u(12.))
            .px(u(4.))
            .children(cards)
            // Enough trailing room for Updates to align with the top even
            // when its rows take less than the viewport.
            .child(div().flex_none().h_full())
            .on_children_prepainted(move |_, window, _| {
                if follow && Self::section_at(&handle) != selected {
                    window.request_animation_frame();
                }
            });
        let scroll = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .tab_group()
            .tab_index(1)
            .tab_stop(false)
            .on_scroll(cx.listener(move |v, _, _, cx| cancel_jump(v, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| cancel_jump(v, cx)))
            .child(ui::scroll("settings-scroll", &p, column).tracked(&self.scroll));
        let body = div().flex().flex_1().min_h_0().gap(u(6.)).p(u(8.)).child(nav).child(scroll);
        let title = div()
            .flex()
            .gap(u(8.))
            .items_center()
            .child(div().flex_none().font_weight(FontWeight::BOLD).child("Settings"))
            .child(div().min_w_0().truncate().text_color(p.text_dim).child("Luna's own behavior"));
        let frame =
            ui::frame_title(&p, "settings", title, u(1100.), close, body).h(u(650.)).relative().track_focus(&self.focus).on_key_down(
                cx.listener(|v, e: &gpui::KeyDownEvent, window, cx| {
                    let key = &e.keystroke;
                    let m = &key.modifiers;
                    if v.ask.is_none() && key.key == "tab" && !(m.control || m.alt || m.platform || m.function) {
                        if m.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    }
                }),
            );
        let frame = match self.ask.clone() {
            Some(ask) => frame.child(self.question(ask, &p, cx).render(&p, "settings-ask")),
            None => frame,
        };
        frame.children(self.trust_browser.as_ref().map(|(id, browser, _)| {
            let title = self
                .environments
                .read(cx)
                .row(id)
                .map_or_else(|| "Choose a trusted folder".into(), |row| format!("Choose a trusted folder for {}", row.name));
            let close = self.act(cx, |v, window, cx| {
                v.trust_browser = None;
                v.focus.focus(window, cx);
                cx.notify();
            });
            div().absolute().inset_0().flex().items_center().justify_center().p(u(12.)).bg(ui::scrim(&p)).occlude().child(ui::frame(
                &p,
                "settings-trusted-browser",
                title,
                u(620.),
                close,
                div().p(u(12.)).tab_group().child(browser.clone()),
            ))
        }))
    }
}

impl SettingsPanel {
    fn general(&self, p: &Palette, tips: bool, width: f32, cx: &Context<Self>) -> Div {
        let prefs = self.models.workspace.read(cx).settled_prefs();
        let pct = self.models.workspace.read(cx).state.ui_scale;
        let steps = scale::STEPS
            .iter()
            .map(|&n| {
                let ws = self.models.workspace.clone();
                let pick: OnClick = Rc::new(move |_, cx| ws.update(cx, |w, cx| w.set_ui_scale(n, cx)));
                (SharedString::from(format!("{n}%")), n == pct, pick)
            })
            .collect();
        let system = scale::system();
        let key = crate::keys::primary_modifier();
        let mut about =
            format!("Everything in the window, the terminals included. {key}+= and {key}+- step it, {key}+0 goes back to 100%.");
        if (system - 1.).abs() > 0.01 {
            about.push_str(&format!(" The system's text size, {:.0}%, is on top of it.", system * 100.));
        }
        if scale::current() < scale::of(pct, system) - 0.001 {
            about.push_str(&format!(
                " The window is too small for all of it: it is drawn at {:.0}% until it is bigger.",
                scale::current() * 100.
            ));
        }
        let steps = ui::segmented("settings-ui-scale", p, steps, true);
        let scale = if width < COMPACT_BELOW {
            // All ten steps fit beneath the description on a small window.
            div()
                .flex()
                .flex_col()
                .child(ui::next_setting_row("settings-scale-row", p, tips, "Window scale", about, div()))
                .child(div().px(u(10.)).child(steps.when(width < 720., |d| d.max_w(u(370.)))))
                .into_any_element()
        } else {
            ui::next_setting_row("settings-scale-row", p, tips, "Window scale", about, steps).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .child(group(p, "Window"))
            .child(ui::setting_row(
                "settings-editor-row",
                p,
                tips,
                "Editor",
                if cfg!(windows) {
                    "Used by Open in editor, and by Ctrl+G in a chat, where it must wait until you close the file: code --wait. Leave blank to use Notepad."
                } else {
                    "Used by Open in editor, and by Ctrl+G in a chat, where it must wait until you close the file: code --wait. Leave blank for neither."
                },
                div()
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(
                        ui::field(p, &self.editor, self.editor_loaded)
                            .w(u(if width < 720. { 190. } else { 244. }))
                            .relative()
                            .selector(|| "settings-editor-input".into()),
                    )
                    .child(ui::primary(
                        "settings-editor-save",
                        p,
                        "Save",
                        prefs.is_some_and(|p| p.editor != self.editor.read(cx).value().trim()),
                        self.act(cx, |v, _, cx| v.save_editor(cx)),
                    )),
            ))
            .child(scale)
            .child(group(p, "Notifications"))
            .child(ui::setting_row(
                "settings-sound-row",
                p,
                tips,
                "Play a sound",
                "Desktop notifications play the system's notification sound.",
                ui::switch(
                    "settings-sound",
                    p,
                    prefs.is_none_or(|x| x.sound),
                    prefs.is_some(),
                    self.act(cx, |v, _, cx| v.set_prefs(|x| x.sound = !x.sound, cx)),
                ),
            ))
            .children(self.gsync_row(p, tips, cx))
    }

    fn gsync_row(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Option<Div> {
        const GUIDE: &str = "See G-SYNC in the user guide's The window and panes.";
        let mut button = None;
        let detail = match &self.gsync {
            GsyncStatus::NoNvidia => return None,
            GsyncStatus::Off => "G-SYNC is off for Luna.".to_owned(),
            GsyncStatus::Available { profile, shared } => {
                let profile = profile.clone();
                let own = shared.is_none();
                let detail = shared.as_ref().map_or_else(
                    || "G-SYNC is not off for Luna.".to_owned(),
                    |apps| format!("G-SYNC is not off for Luna. {}", apps.scope(&profile)),
                );
                button = Some(ui::button(
                    "settings-gsync-turn-off",
                    p,
                    if self.gsync_busy { "Turning off…" } else { "Turn off" },
                    !self.gsync_busy,
                    self.act(cx, move |v, _, cx| v.check_gsync(Some((profile.clone(), own)), cx)),
                ));
                detail
            }
            GsyncStatus::Unavailable { reason } => format!("{reason} {GUIDE}"),
            GsyncStatus::Unreadable => format!("Luna could not read its G-SYNC setting. {GUIDE}"),
        };
        Some(div().child(group(p, "Display")).child(ui::setting_row(
            "settings-gsync-row",
            p,
            tips,
            "NVIDIA G-SYNC",
            detail,
            div().children(button),
        )))
    }

    fn chats(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let start = self.models.workspace.read(cx).settled_prefs().map(|x| x.new_chat);
        let on = start.is_some();
        let NewChatStart { worktree, tools } = start.unwrap_or_default();
        let copy = self.copy_on_select.as_deref();
        let copy_choices = COPY_ON_SELECT
            .iter()
            .map(|&(value, label)| {
                (SharedString::from(label), copy == Some(value), self.act(cx, move |v, _, cx| v.set_copy_on_select(value, cx)))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(group(p, "New chats"))
            .child(ui::setting_row(
                "settings-new-worktree-row",
                p,
                tips,
                "New chats start in a git worktree",
                "In a folder in git, a new chat starts in its own worktree. The new-chat dialog's box is for that chat alone.",
                ui::switch(
                    "settings-new-worktree",
                    p,
                    worktree,
                    on,
                    self.act(cx, |v, _, cx| v.set_prefs(|x| x.new_chat.worktree = !x.new_chat.worktree, cx)),
                ),
            ))
            .child(ui::next_setting_row(
                "settings-new-tools-row",
                p,
                tips,
                "New chats get Luna tools",
                "Tools such as starting helpers cost about 2,500 tokens per request.",
                ui::switch(
                    "settings-new-tools",
                    p,
                    tools,
                    on,
                    self.act(cx, |v, _, cx| v.set_prefs(|x| x.new_chat.tools = !x.new_chat.tools, cx)),
                ),
            ))
            .child(group(p, "Selection"))
            .child(ui::setting_row(
                "settings-copy-on-select-row",
                p,
                tips,
                "Copy on select",
                "Choose whether terminal selection copies text. As the account has it leaves the CLI's own setting.",
                ui::segmented("settings-copy-on-select", p, copy_choices, copy.is_some()),
            ))
    }

    fn agents(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        use super::{DELEGATE_COMPACT_DEFAULT, DELEGATE_COMPACT_MAX, DELEGATE_COMPACT_MIN, DELEGATE_COMPACT_STEP};

        let h = self.helpers.clone();
        let ready = h.is_some();
        let h = h.unwrap_or_default();
        let n = h.max_helpers;
        let (min, max) = (h.min, h.max);
        let stepper = ui::stepper(
            "settings-helpers",
            p,
            n.to_string(),
            (ready && n > min).then(|| self.act(cx, move |v, _, cx| v.set_max_helpers(n - 1, cx))),
            (ready && n < max).then(|| self.act(cx, move |v, _, cx| v.set_max_helpers(n + 1, cx))),
        );
        let tokens = h.delegate_auto_compact_tokens;
        let choices = [("CLI default", 0), ("Custom", if tokens == 0 { DELEGATE_COMPACT_DEFAULT } else { tokens })];
        let compaction = div()
            .flex()
            .items_center()
            .gap(u(4.))
            .child(ui::segmented(
                "settings-delegate-compact",
                p,
                choices
                    .into_iter()
                    .map(|(label, value)| {
                        (label.into(), value == tokens, self.act(cx, move |v, _, cx| v.set_delegate_auto_compact_tokens(value, cx)))
                    })
                    .collect(),
                ready,
            ))
            .child(ui::stepper(
                "settings-delegate-compact-step",
                p,
                format!("{}k", choices[1].1 / 1_000),
                (ready && tokens > DELEGATE_COMPACT_MIN)
                    .then(|| self.act(cx, move |v, _, cx| v.set_delegate_auto_compact_tokens(tokens - DELEGATE_COMPACT_STEP, cx))),
                (ready && tokens != 0 && tokens < DELEGATE_COMPACT_MAX)
                    .then(|| self.act(cx, move |v, _, cx| v.set_delegate_auto_compact_tokens(tokens + DELEGATE_COMPACT_STEP, cx))),
            ));
        div()
            .flex()
            .flex_col()
            .gap(u(2.))
            .child(group(p, "Helpers"))
            .child(ui::setting_row(
                "settings-helpers-row",
                p,
                tips,
                "Helpers per chat",
                "The most helpers at work under one chat, including their helpers. A turn running or waiting on a question takes a place.",
                stepper,
            ))
            .child(ui::next_setting_row(
                "settings-delegate-compact-row",
                p,
                tips,
                "Delegates' auto-compaction",
                "By default, the CLI manages compaction. Custom sets a limit in thousands of tokens at each delegate's start.",
                compaction,
            ))
            .child(group(p, "Trusted folders"))
            .child(self.trusted_group("This PC", Target::ThisPc, None, p, tips, cx))
            .children(self.environments.read(cx).rows().iter().filter_map(|row| {
                let target = Target::Docker(EnvironmentId::try_from(row.id.clone()).ok()?);
                Some(div().child(ui::fade(p)).child(self.trusted_group(&row.name, target, Some(row), p, tips, cx)))
            }))
    }

    fn trusted_group(&self, name: &str, target: Target, row: Option<&Environment>, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        if let Some(row) = row
            && let Err(why) = self.guest(row, cx)
        {
            let id = format!("settings-trusted-row-{}", row.id);
            let way = self.way(&format!("settings-trusted-{}", row.id), row, p, cx);
            return div().child(ui::setting_row(&id, p, tips, name.to_owned(), why, div().children(way)));
        }
        let guest = row.and_then(|row| self.guest_trust.get(&row.id));
        let (key, roots, scope) = match &target {
            Target::ThisPc => (String::new(), self.trusted.as_ref(), Some(Attachment::capture(&self.models.host))),
            Target::Docker(id) => (format!("-{}", id.as_str()), guest.and_then(|g| g.roots.as_ref()), guest.map(|g| g.scope.clone())),
        };
        let reason = guest
            .and_then(|g| g.error.clone())
            .or_else(|| {
                self.trust_writes
                    .get(&target)
                    .filter(|pending| pending.ensure_current().is_ok())
                    .map(|_| "Saving trusted folders...".into())
            })
            .or_else(|| roots.is_none().then(|| "Reading trusted folders...".into()));
        let pick_target = target.clone();
        let mut list = div().flex().flex_col().child(ui::setting_row(
            &format!("settings-trusted-row{key}"),
            p,
            tips,
            name.to_owned(),
            reason.clone().unwrap_or_else(|| "Codex trusts projects under these folders.".into()),
            ui::button(
                &format!("settings-trusted-add{key}"),
                p,
                "Add folder...",
                reason.is_none(),
                self.act(cx, move |v, window, cx| v.pick_trusted_folder(pick_target.clone(), window, cx)),
            )
            .tip(tips && reason.is_some(), p, reason.clone().into_iter().map(Into::into).collect()),
        ));
        let hooks = match &target {
            Target::ThisPc => self.trust_codex_hooks,
            Target::Docker(_) => guest.and_then(|g| g.hooks),
        };
        let switch_scope = scope.clone();
        let switch_target = target.clone();
        list = list.child(ui::next_setting_row(
            &format!("settings-trust-codex-hooks-row{key}"),
            p,
            tips,
            "Trust hooks in trusted Codex folders",
            "New and edited hooks can run outside the sandbox without review on the next start or resume.",
            ui::switch(
                &format!("settings-trust-codex-hooks{key}"),
                p,
                hooks.unwrap_or_default(),
                hooks.is_some() && reason.is_none(),
                self.act(cx, move |v, _, cx| {
                    if let (Some(on), Some(scope)) = (hooks, &switch_scope) {
                        match &switch_target {
                            Target::ThisPc => v.set_trust_codex_hooks(!on, cx),
                            Target::Docker(id) => v.set_guest_trust_codex_hooks(id.as_str().into(), scope, !on, cx),
                        }
                    }
                }),
            ),
        ));
        if let (Some(roots), Some(scope)) = (roots, scope) {
            if roots.is_empty() {
                list = list.child(ui::note(p, "No trusted folders.").px(u(10.)));
            }
            for (i, root) in roots.iter().enumerate() {
                let remove = root.clone();
                let scope = scope.clone();
                let target = target.clone();
                let paths = scope.session_paths();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(6.))
                        .px(u(10.))
                        .py(u(2.))
                        .child(
                            ui::target_path(p, paths, root).flex_1().id(SharedString::from(format!("settings-trusted-path{key}-{i}"))).tip(
                                tips,
                                p,
                                vec![paths.full_display(root).into_owned().into()],
                            ),
                        )
                        .child(
                            ui::button(
                                &format!("settings-trusted-remove{key}-{i}"),
                                p,
                                "Remove",
                                reason.is_none(),
                                self.act(cx, move |v, _, cx| v.edit_trusted_on(&scope, target.clone(), remove.clone(), false, cx)),
                            )
                            .tip(
                                tips && reason.is_some(),
                                p,
                                reason.clone().into_iter().map(Into::into).collect(),
                            ),
                        ),
                );
            }
        }
        list
    }

    /// A CLI in every place: This PC, then each environment.
    fn cli_group(&self, provider: Provider, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let gel = match provider {
            Provider::Claude => ui::Gel::claude(p),
            Provider::Codex => ui::Gel::codex(p),
        };
        let rows = self.environments.read(cx).rows();
        let here = (!rows.is_empty()).then_some("This PC");
        div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .child(group(p, provider.label()).child(ui::capsule_gel(gel, false, provider.label())))
            .child(self.cli_rows(None, here, &self.clis[slot(provider)], provider, p, tips, cx))
            .children(rows.iter().map(|row| match self.guest(row, cx).map(|_| self.guest_clis.get(&row.id)) {
                Ok(Some(guest)) => {
                    let state = &guest.clis[slot(provider)];
                    self.cli_rows(Some(row.id.clone()), Some(&row.name), state, provider, p, tips, cx)
                }
                other => {
                    let id = format!("settings-cli-version-{}-{}", provider.key(), row.id);
                    let why = other.err().unwrap_or_else(|| "Connecting…".into());
                    let way = self.way(&format!("settings-cli-{}-{}", provider.key(), row.id), row, p, cx);
                    div().child(ui::next_setting_row(&id, p, tips, row.name.clone(), why, div().children(way)))
                }
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn cli_rows(
        &self,
        place: Place,
        name: Option<&str>,
        state: &CliState,
        provider: Provider,
        p: &Palette,
        tips: bool,
        cx: &Context<Self>,
    ) -> Div {
        let status = state.status.clone();
        let versions = state.versions.clone().unwrap_or_default();
        let passing = status.as_ref().is_some_and(CliStatus::passing);
        let version = versions
            .current()
            .map(|r| r.version.clone())
            .or_else(|| status.as_ref().and_then(|s| s.version.clone()))
            .unwrap_or_else(|| "-".into());
        let key = place.as_ref().map_or_else(|| provider.key().to_owned(), |id| format!("{}-{id}", provider.key()));
        let (rolled_place, checked_place) = (place.clone(), place);
        let line = status.as_ref().map_or_else(|| "No status yet.".into(), CliStatus::line);
        let (label, desc, open) = versions.roll_back_offer();
        let rollback = ui::button(
            &format!("settings-cli-rollback-{key}"),
            p,
            if state.rolling { "Rolling back...".to_owned() } else { label },
            open && !state.rolling,
            self.act(cx, move |v, _, cx| v.ask_roll_back_of(rolled_place.clone(), provider, cx)),
        )
        .tip(tips, p, vec![desc.into()]);
        let done = state.rolled.as_ref().map(|r| match r {
            Ok(done) => ui::alert(p, Tone::Done, format!("Rolled back {}: {} \u{2192} {}.", provider.label(), done.from, done.to)),
            Err(e) => ui::alert(p, Tone::Trouble, e.clone()),
        });
        let title = name.map_or_else(|| format!("Version {version}"), |name| format!("{name}: version {version}"));
        let mut group = div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .child(ui::setting_row(
                &format!("settings-cli-version-{key}"),
                p,
                tips,
                title,
                line,
                div()
                    .flex()
                    .gap(u(4.))
                    .items_center()
                    .child(ui::button(
                        &format!("settings-cli-check-{key}"),
                        p,
                        if passing { "Checking..." } else { "Check" },
                        !passing,
                        self.act(cx, move |v, _, cx| v.check_cli_of(checked_place.clone(), provider, cx)),
                    ))
                    .child(rollback),
            ))
            .children(done);
        if let Some(c) = versions.canary.as_ref().filter(|c| !c.failures.is_empty()) {
            group = group.child(ui::alert(
                p,
                Tone::Attention,
                format!(
                    "{} of the {} sessions started on {} {} so far failed soon after starting.",
                    c.failures.len(),
                    c.watched,
                    provider.label(),
                    c.version
                ),
            ));
        }
        for row in versions.versions.iter().filter(|r| r.bad.as_deref().is_some_and(|b| b.starts_with("rolled back"))) {
            group = group.child(ui::next_setting_row(
                &format!("settings-{key}-rolled-back-{}", row.dir),
                p,
                tips,
                format!("Rolled back from {}", row.version),
                row.bad.as_deref().unwrap_or_default(),
                ui::badge(p, Some(p.error), "Turned away"),
            ));
        }
        let installed: Vec<String> = versions
            .versions
            .iter()
            .map(|r| {
                let tags: Vec<&str> = [
                    r.current.then_some("current"),
                    r.previous.then_some("previous"),
                    (r.in_use && !r.current).then_some("in use"),
                    r.bad.is_some().then_some("turned away"),
                    r.below_floor.then_some("too old to run"),
                ]
                .into_iter()
                .flatten()
                .collect();
                if tags.is_empty() { r.version.clone() } else { format!("{} ({})", r.version, tags.join(", ")) }
            })
            .collect();
        if !installed.is_empty() {
            group = group.child(ui::note(p, format!("Installed: {}", installed.join(", "))).px(u(10.)));
        }
        group.children(state.error.clone().map(|e| ui::alert(p, Tone::Trouble, e)))
    }

    fn updates(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let vitals = self.models.status.read(cx);
        let phase = vitals.phase();
        let checking = vitals.checking();
        let (status, can_install, update_label) = match phase {
            _ if checking => ("Checking for an update...".into(), false, "Update..."),
            Update::Idle => (
                vitals.current_at().map_or_else(
                    || "Not checked yet.".into(),
                    |at| format!("This is the newest version (checked {}).", panels::local_time(at as i64)),
                ),
                false,
                "Update...",
            ),
            Update::Available(offer) => (format!("Version {} is out.", offer.version), true, "Update..."),
            Update::Downloading { offer, got, total } => {
                let pct = crate::status::percent(*got, *total).map(|p| format!(": {p}%")).unwrap_or_default();
                (format!("Downloading {}{pct}", offer.version), false, "Update...")
            }
            Update::Stopping(offer) => (format!("Stopping the sessions before installing {}...", offer.version), false, "Update..."),
            Update::Installing(offer) => {
                (format!("Starting the installer of {}: Luna closes and comes back on it.", offer.version), false, "Update...")
            }
            Update::Unsaved { offer, .. } => {
                (format!("{} waits: Luna could not write what it holds first.", offer.version), true, "Choose...")
            }
            Update::Failed { offer, why } => (format!("The update failed: {why}"), offer.is_some(), "Update..."),
        };
        let buttons = div()
            .flex()
            .gap(u(4.))
            .items_center()
            .child(ui::button("settings-update-check", p, "Check", !checking && !phase.busy(), self.act(cx, |v, _, cx| v.check_update(cx))))
            .child(ui::primary("settings-update-install", p, update_label, can_install, self.act(cx, |v, _, cx| v.open_update(cx))));
        let core = self.models.core.read(cx).link();
        let core_status = match (&core.state, &core.core) {
            (LinkState::Up, Some(c)) => {
                let version = if self.version.as_deref() == Some(c.version.as_str()) {
                    "Same version as Luna.".into()
                } else {
                    format!("Version {}.", c.version)
                };
                format!("Running since {}, pid {}. {version}", panels::local_time(c.started as i64), c.pid)
            }
            (LinkState::Starting, _) => "Starting...".into(),
            (_, _) => format!("Not running{}", core.error.as_ref().map(|e| format!(": {e}")).unwrap_or_default()),
        };
        let held = vitals.core_held();
        let up = core.state == LinkState::Up;
        let starting = core.state == LinkState::Starting;
        div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .child(group(p, "Luna"))
            .child(ui::setting_row(
                "settings-luna-update",
                p,
                tips,
                format!("Version {}", self.version.as_deref().unwrap_or("-")),
                status,
                buttons,
            ))
            .child(ui::next_setting_row(
                "settings-core-update",
                p,
                tips,
                "Luna core",
                core_status,
                ui::button(
                    "settings-core-restart",
                    p,
                    if up { "Restart" } else { "Start" },
                    !starting && !held,
                    self.act(cx, |v, _, cx| v.models.restart_core(cx)),
                ),
            ))
            .child(note(p, "Restarting the core ends its sessions. Chats resume from their transcripts."))
            .children(Provider::ALL.map(|provider| self.cli_group(provider, p, tips, cx)))
            .children((!self.environments.read(cx).rows().is_empty()).then(|| {
                let open = self.act(cx, |_, window, cx| window.defer(cx, |window, cx| panels::open_environment(None, window, cx)));
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(8.))
                    .px(u(10.))
                    .child(ui::note(p, "An environment's own updates are on its page."))
                    .child(ui::link("settings-open-environments", p, "Open Environments", true, open))
            }))
            .child(note(p, "Luna watches the first three sessions on a new CLI version. Two early failures trigger an automatic rollback. Rolling back uses the previous version and checks its files and minimum supported version. Running sessions keep the version they started with."))
    }

    fn question(&self, ask: Ask, _p: &Palette, cx: &Context<Self>) -> Confirm {
        let (title, body, yes): (String, String, String) = match &ask {
            Ask::RollBack { place, provider, from, to, .. } => (
                roll_back_title(*provider, from, to),
                format!(
                    "{}Luna goes back to {to}, the version it kept before {from}. {from} is not installed again while it is the newest \
                     release, only a different one. Sessions already running keep the version they started with.",
                    place
                        .as_ref()
                        .and_then(|id| self.environments.read(cx).row(id))
                        .map_or_else(String::new, |row| format!("In {}: ", row.name)),
                ),
                "Roll back".to_owned(),
            ),
        };
        Confirm {
            title: title.into(),
            body: body.into(),
            yes: yes.into(),
            on_yes: self.act(cx, |v, _, cx| v.yes(cx)),
            on_no: self.act(cx, |v, _, cx| {
                v.ask = None;
                cx.notify();
            }),
        }
    }

    /// For the tests: the question up, by what it asks.
    #[cfg(test)]
    pub fn asking(&self) -> Option<&'static str> {
        self.ask.as_ref().map(|a| match a {
            Ask::RollBack { .. } => "roll-back",
        })
    }

    /// The question answered yes, as its button does.
    #[cfg(test)]
    pub fn answer_yes(&mut self, cx: &mut Context<Self>) {
        self.yes(cx);
    }

    /// The question's Cancel.
    #[cfg(test)]
    pub fn answer_no(&mut self, cx: &mut Context<Self>) {
        self.ask = None;
        cx.notify();
    }
}

fn roll_back_title(provider: Provider, from: &str, to: &str) -> String {
    format!("Roll back {} from {from} to {to}?", provider.label())
}

/// The question's title where it is a rollback's, for the tests.
#[cfg(test)]
pub fn roll_back_asked(panel: &SettingsPanel) -> Option<String> {
    match &panel.ask {
        Some(Ask::RollBack { provider, from, to, .. }) => Some(roll_back_title(*provider, from, to)),
        _ => None,
    }
}

/// The panel's text for a CLI, for the tests.
#[cfg(test)]
pub fn cli_line(panel: &SettingsPanel, p: Provider) -> Option<String> {
    panel.clis[slot(p)].status.as_ref().map(CliStatus::line)
}
