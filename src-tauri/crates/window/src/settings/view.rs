//! The settings window's view, and what each of its rows asks of the host.

use super::{
    COPY_ON_SELECT, CREATE, CliState, CliStatus, CliVersions, CoordinatorWork, EnvironmentGrantsChanged, EnvironmentSettled,
    EnvironmentWork, Environments, HelperSettings, Page, RolledBack, UpdateProgress,
};
use crate::desktop::{GsyncStatus, Pick, PickKind, cmd as desktop_cmd};
use crate::dto::LinkState;
use crate::host::Attachment;
use crate::identity::{EnvironmentId, Target};
use crate::kit::{self as ui, Confirm, OnClick, Tipped, Tone};
use crate::models::{DeliveryChanged, Models, NewEpoch};
use crate::motion;
use crate::panels::{NewChatStart, PanelLayer, Prefs, Provider, ask, cmd};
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
    RollBack { provider: Provider, from: String, to: String, scope: Attachment },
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
    environment_name: Entity<InputState>,
    cancel_download: Option<(u64, Option<String>)>,
    environments: Option<Environments>,
    // An event can arrive while a slower Docker status read is in flight.
    delivery: HashMap<String, DeliveryChanged>,
    environment_epoch: u64,
    environment_check: Option<gpui::Task<()>>,
    environment_status_checks: HashMap<Option<String>, gpui::Task<()>>,
    environment_offers_requested: bool,
    /// The guest link revision an offer was last asked for, by environment:
    /// a mismatch that arrives later asks once more, never in a loop.
    offers_asked: HashMap<String, u64>,
    guest_links: HashMap<String, (gpui::EntityId, Subscription)>,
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
const HOST_READ_DESCRIPTION: &str = "Containers started from this environment can mount these folders read-only without asking. Writes need approval each time. Your profile, drive roots, Luna data, and account folders are always refused.";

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

fn begin_environment(models: &Models, key: &str, work: EnvironmentWork, cx: &mut App) {
    models.core.update(cx, |core, cx| {
        core.environment_work.insert(key.to_owned(), work);
        cx.notify();
    });
}

fn finish_environment(
    models: &Models,
    scope: &Attachment,
    id: String,
    name: String,
    command: &str,
    mut reply: Result<Environments, String>,
    cx: &mut App,
) {
    let current = scope.ensure_current().is_ok();
    let recorded = reply.as_mut().ok().and_then(|rows| rows.work.take());
    if let Some(recorded) = &recorded
        && !recorded.canceled_download
        && let Some(Err(why)) = &recorded.result
    {
        // The command itself was answered, so `ask` logged no failure.
        log::warn!("{command}: {why}");
        reply = Err(why.clone());
    }
    let (outcome, rows) = match reply {
        Ok(rows) if command == cmd::ENVIRONMENT_CREATE && rows.canceled_download => (EnvironmentWork::Canceled, None),
        Ok(mut rows) => {
            let message = rows.cleanup_notice.take().unwrap_or_else(|| {
                match command {
                    cmd::ENVIRONMENT_CREATE => "Environment created",
                    cmd::ENVIRONMENT_ATTACH => "Connection requested",
                    cmd::ENVIRONMENT_START => "Environment started",
                    cmd::ENVIRONMENT_STOP => "Environment stopped",
                    cmd::ENVIRONMENT_REMOVE => "Environment removed",
                    cmd::ENVIRONMENT_FORGET => "Environment forgotten",
                    cmd::ENVIRONMENT_HOST_READ => "Folder access changed",
                    cmd::ENVIRONMENT_REVOKE_NETWORK => "Network access revoked",
                    _ => "Environment maintenance finished",
                }
                .into()
            });
            let message = if id == CREATE { format!("{name} · {message}") } else { message };
            (EnvironmentWork::Done(message), rows.registry_error.is_none().then_some(rows))
        }
        Err(reason) => {
            let lifecycle = match command {
                cmd::ENVIRONMENT_REMOVE => Some(true),
                cmd::ENVIRONMENT_STOP => Some(false),
                _ => None,
            };
            (EnvironmentWork::Failed { reason, lifecycle }, None)
        }
    };
    if recorded.is_none()
        && current
        && !matches!(outcome, EnvironmentWork::Canceled)
        && (!crate::panels::settings_open(cx)
            || matches!(outcome, EnvironmentWork::Failed { .. })
            || matches!(command, cmd::ENVIRONMENT_REMOVE | cmd::ENVIRONMENT_FORGET))
    {
        let body = match &outcome {
            EnvironmentWork::Done(message) => message,
            EnvironmentWork::Failed { reason, .. } => reason,
            EnvironmentWork::Pending(_) | EnvironmentWork::Creating(_) | EnvironmentWork::Canceled => unreachable!(),
        };
        models.workspace.update(cx, |w, cx| w.on_notice(name, body.clone(), None, cx));
    }
    models.core.update(cx, |core, cx| {
        if current {
            if let Some(recorded) = &recorded {
                super::work::report_environment_work(core, &models.workspace.downgrade(), scope, recorded, cx);
            }
            core.environment_work.insert(id.clone(), outcome);
        } else {
            core.environment_work.remove(&id);
        }
        cx.emit(EnvironmentSettled { id, rows: rows.filter(|_| current) });
        cx.notify();
    });
}

impl SettingsPanel {
    pub fn new(models: Models, layer: WeakEntity<PanelLayer>, window: &mut Window, cx: &mut Context<Self>) -> SettingsPanel {
        let editor =
            cx.new(|cx| InputState::new(window, cx).placeholder(if cfg!(windows) { "notepad" } else { "e.g. code --reuse-window" }));
        let environment_name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. work"));
        let subs = vec![
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| {
                v.refresh_guest_trust(cx);
                cx.notify();
            }),
            cx.observe(&models.shell, |_, _, cx| cx.notify()),
            cx.observe(&models.core, |_, _, cx| cx.notify()),
            cx.subscribe(&models.core, |v, _, settled: &EnvironmentSettled, cx| {
                if settled.id == CREATE {
                    v.cancel_download = None;
                }
                v.delivery.remove(&settled.id);
                if let Some(rows) = &settled.rows
                    && let Some(local) = v.environments.as_mut().filter(|local| local.revision == rows.revision)
                    && let Some(row) = local.environments.iter_mut().find(|r| r.id == settled.id)
                {
                    if let Some(current) = rows.environments.iter().find(|r| r.id == settled.id) {
                        *row = current.clone();
                    } else {
                        local.environments.retain(|r| r.id != settled.id);
                    }
                }
                v.refresh_environments(cx);
            }),
            cx.subscribe(&models.core, |v, _, change: &DeliveryChanged, cx| {
                v.delivery.insert(change.id.clone(), change.clone());
                cx.notify();
            }),
            cx.subscribe(&models.core, |v, _, _: &EnvironmentGrantsChanged, cx| {
                v.refresh_environments(cx);
            }),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| {
                v.cancel_download = None;
                v.delivery.clear();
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
            cx.subscribe_in(&environment_name, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { .. } => this.create_environment(cx),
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
            environment_name,
            cancel_download: None,
            environments: None,
            delivery: Default::default(),
            environment_epoch: 0,
            environment_check: None,
            environment_status_checks: HashMap::new(),
            environment_offers_requested: false,
            offers_asked: HashMap::new(),
            guest_links: HashMap::new(),
            version: None,
            helpers: None,
            trusted: None,
            guest_trust: HashMap::new(),
            trust_writes: HashMap::new(),
            trust_browser: None,
            trust_codex_hooks: None,
            copy_on_select: None,
            clis: Default::default(),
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

    fn refresh_environments(&mut self, cx: &mut Context<Self>) {
        self.environment_epoch += 1;
        self.environment_status_checks.clear();
        self.environment_offers_requested = false;
        self.offers_asked.clear();
        let epoch = self.environment_epoch;
        let scope = Attachment::capture(&self.models.host);
        self.environment_check = Some(cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_secs(3);
            loop {
                let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({})).await;
                let next = this.update(cx, |v, cx| {
                    if scope.ensure_current().is_err() || epoch != v.environment_epoch {
                        return false;
                    }
                    match result {
                        Ok(mut rows) if rows.registry_error.is_none() => {
                            if let Some(local) = v.environments.as_ref().filter(|old| old.revision == rows.revision) {
                                rows.available |= local.available;
                                rows.can_create |= local.can_create;
                                for row in &mut rows.environments {
                                    if let Some(old) =
                                        local.environments.iter().find(|old| old.id == row.id && old.fingerprint == row.fingerprint)
                                    {
                                        row.keep_check_from(old);
                                    }
                                }
                            }
                            let ids: Vec<_> = rows.environments.iter().map(|row| row.id.clone()).collect();
                            v.environments = Some(rows);
                            if ids.is_empty() {
                                v.check_environment_status(None, scope.clone(), epoch, cx);
                            }
                            for id in ids {
                                v.check_environment_status(Some(id), scope.clone(), epoch, cx);
                            }
                            v.refresh_guest_trust(cx);
                            cx.notify();
                            false
                        }
                        failure => {
                            let why = failure.map(|rows| rows.registry_error.unwrap_or_default()).unwrap_or_else(|why| why);
                            if let Some(rows) = v.environments.as_mut() {
                                rows.status_error = Some(why);
                            } else {
                                v.error = Some((Page::General, why));
                            }
                            cx.notify();
                            true
                        }
                    }
                });
                if !matches!(next, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(delay).await;
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }));
    }

    fn check_environment_status(&mut self, id: Option<String>, scope: Attachment, epoch: u64, cx: &mut Context<Self>) {
        self.environment_status_checks.insert(
            id.clone(),
            cx.spawn(async move |this, cx| {
                let mut delay = Duration::from_secs(3);
                loop {
                    let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({"checkStatus":true,"id":id})).await;
                    let retry = this.update(cx, |v, cx| {
                        if scope.ensure_current().is_err() || epoch != v.environment_epoch {
                            return false;
                        }
                        let Some(local) = v.environments.as_mut() else { return false };
                        let (status, mut problem) = match result {
                            Ok(rows) if rows.registry_error.is_none() && rows.revision == local.revision => (Some(rows), None),
                            Ok(rows) if rows.registry_error.is_none() => return true,
                            Ok(rows) => (None, rows.registry_error),
                            Err(why) => (None, Some(why)),
                        };
                        if let Some(rows) = &status {
                            local.available = rows.available;
                            local.can_create = rows.can_create;
                        }
                        let engine_problem = status.as_ref().and_then(|rows| rows.status_error.clone());
                        let retry = if let Some(id) = &id {
                            let Some(index) = local.environments.iter().position(|row| &row.id == id) else { return false };
                            if let Some(rows) = status {
                                let mut persisted = false;
                                let mut stopped = false;
                                if let Some(mut checked) = rows.environments.into_iter().find(|row| &row.id == id) {
                                    persisted = checked.lifecycle_failure.is_some();
                                    stopped = checked.status == "Stopped";
                                    let row = &mut local.environments[index];
                                    if checked.fingerprint == row.fingerprint {
                                        checked.offered_digest = row.offered_digest.take();
                                        checked.refresh_error = row.refresh_error.take();
                                    }
                                    // The latest catalog owns grants. A joined status read
                                    // may have started before a grant changed.
                                    checked.host_read.clone_from(&row.host_read);
                                    checked.network_joins.clone_from(&row.network_joins);
                                    *row = checked;
                                } else {
                                    local.environments.remove(index);
                                }
                                let gone = local.environments.get(index).is_none_or(|row| &row.id != id);
                                v.models.core.update(cx, |core, _| {
                                if matches!(core.environment_work.get(id), Some(EnvironmentWork::Failed { lifecycle: Some(removal), .. })
                                    if persisted || gone || (stopped && !removal))
                                {
                                    core.environment_work.remove(id);
                                }
                            });
                            } else {
                                let row = &mut local.environments[index];
                                row.status_read_error = problem.take();
                                row.status_retry = true;
                            }
                            local.environments.get(index).is_some_and(|row| &row.id == id && row.retry_status())
                        } else {
                            local.available = status.is_some_and(|rows| rows.available);
                            local.can_create = local.available;
                            !local.available
                        };
                        local.status_error = if id.is_none() {
                            problem.or(engine_problem)
                        } else {
                            local
                                .environments
                                .iter()
                                .any(|row| !row.checking() && row.retry_status())
                                .then(|| "Waiting for Docker status. Luna will retry.".into())
                        };
                        if local.available && !local.environments.is_empty() && !v.environment_offers_requested {
                            v.environment_offers_requested = true;
                            v.refresh_environment_offers(scope.clone(), epoch, cx);
                        }
                        v.refresh_guest_trust(cx);
                        cx.notify();
                        retry
                    });
                    if !matches!(retry, Ok(true)) {
                        return;
                    }
                    cx.background_executor().timer(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(30));
                    if !matches!(this.update(cx, |v, _| epoch == v.environment_epoch), Ok(true)) {
                        return;
                    }
                }
            }),
        );
    }

    fn refresh_environment_offers(&mut self, scope: Attachment, epoch: u64, cx: &mut Context<Self>) {
        // The core works out a mismatch's offer as it answers, so this
        // question covers every link that is one now.
        for (id, revision) in self.mismatches(cx) {
            self.offers_asked.insert(id, revision);
        }
        cx.spawn(async move |this, cx| {
            let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({"checkUpdates":true})).await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() || epoch != v.environment_epoch {
                    return;
                }
                if let Some(rows) = v.environments.as_mut() {
                    match result {
                        Ok(offers) => rows.merge_offers(offers),
                        Err(why) => rows.update_error = Some(why),
                    }
                    v.ask_missing_offers(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A Refresh or Update is offered only for a link that is a mismatch
    /// when the offers are asked. One that turns into a mismatch later, or
    /// was one before the offers came back, asks again, once per link state.
    fn ask_missing_offers(&mut self, cx: &mut Context<Self>) {
        if !self.environment_offers_requested {
            return;
        }
        let missing = self.mismatches(cx).into_iter().any(|(id, revision)| {
            self.offers_asked.get(&id) != Some(&revision)
                && self
                    .environments
                    .as_ref()
                    .is_some_and(|rows| rows.environments.iter().any(|row| row.id == id && row.offered_digest.is_none()))
        });
        if missing {
            self.refresh_environment_offers(Attachment::capture(&self.models.host), self.environment_epoch, cx);
        }
    }

    /// The rows whose guest link is a mismatch now, with its revision.
    fn mismatches(&self, cx: &App) -> Vec<(String, u64)> {
        let rows = self.environments.iter().flat_map(|rows| &rows.environments);
        rows.filter(|row| self.environment_pending(&row.id, cx).is_none())
            .filter_map(|row| {
                let id = EnvironmentId::try_from(row.id.clone()).ok()?;
                let link = crate::target_models(&Target::Docker(id), cx)?.core.read(cx).link().clone();
                (link.state == LinkState::Mismatch).then(|| (row.id.clone(), link.revision))
            })
            .collect()
    }

    /// Hears of a guest link change only while Settings holds its rows.
    fn watch_guest_links(&mut self, cx: &mut Context<Self>) {
        let guests: HashMap<_, _> = self
            .environments
            .iter()
            .flat_map(|rows| &rows.environments)
            .filter_map(|row| {
                let id = EnvironmentId::try_from(row.id.clone()).ok()?;
                Some((row.id.clone(), crate::target_models(&Target::Docker(id), cx)?.core))
            })
            .collect();
        self.guest_links.retain(|id, (entity, _)| guests.get(id).is_some_and(|core| core.entity_id() == *entity));
        for (id, core) in guests {
            self.guest_links.entry(id.clone()).or_insert_with(|| {
                (
                    core.entity_id(),
                    cx.observe(&core, move |v, _, cx| {
                        let scope = Attachment::capture(&v.models.host);
                        v.check_environment_status(Some(id.clone()), scope, v.environment_epoch, cx);
                        v.ask_missing_offers(cx);
                        cx.notify();
                    }),
                )
            });
        }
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
        if self.models.host.offers_environments() {
            self.environments = None;
            self.refresh_environments(cx);
        }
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
            self.refresh_cli_on(&scope, p, cx);
        }
        cx.notify();
    }

    fn change_environment(&mut self, command: &'static str, args: Value, cx: &mut Context<Self>) {
        let key = args["id"].as_str().unwrap_or(CREATE).to_owned();
        if self.environment_pending(&key, cx).is_some() {
            return;
        }
        let name = args["name"].as_str().map_or_else(|| self.environment_title(&key), str::to_owned);
        let scope = Attachment::capture(&self.models.host);
        let work = match command {
            cmd::ENVIRONMENT_CREATE => EnvironmentWork::Creating(name.clone()),
            cmd::ENVIRONMENT_ATTACH => EnvironmentWork::Pending("Attaching…"),
            cmd::ENVIRONMENT_HOST_READ => EnvironmentWork::Pending("Changing folder access…"),
            cmd::ENVIRONMENT_REVOKE_NETWORK => EnvironmentWork::Pending("Revoking network access…"),
            _ => unreachable!("environment change command"),
        };
        let native = self.models.clone();
        begin_environment(&native, &key, work, cx);
        cx.spawn(async move |_, cx| {
            let reply = ask::<Environments>(&scope, command, args).await;
            cx.update(|cx| finish_environment(&native, &scope, key, name, command, reply, cx));
        })
        .detach();
    }

    fn environment_title(&self, id: &str) -> String {
        self.environments
            .as_ref()
            .and_then(|rows| rows.environments.iter().find(|row| row.id == id))
            .map_or_else(|| id.to_owned(), |row| row.name.clone())
    }

    fn create_environment(&mut self, cx: &mut Context<Self>) {
        let name = self.environment_name.read(cx).value().trim().to_owned();
        if !name.is_empty()
            && self.models.core.read(cx).coordinator_work.is_some()
            && self.environments.as_ref().is_some_and(|rows| rows.can_create)
        {
            self.change_environment(cmd::ENVIRONMENT_CREATE, json!({"name":name}), cx);
        }
    }

    fn pick_host_read(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.environment_pending(&id, cx).is_some() {
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        let pick =
            Pick { kind: PickKind::Folder, title: Some("Grant read access to a Windows folder".into()), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await.and_then(|path| {
                scope.ensure_current()?;
                path.map(|path| path.into_os_string().into_string().map_err(|_| "The folder path is not Unicode.".to_string())).transpose()
            });
            let _ = this.update(cx, |v, cx| match result {
                Ok(Some(path)) => v.change_environment(cmd::ENVIRONMENT_HOST_READ, json!({"id":id,"path":path,"add":true}), cx),
                Ok(None) => {}
                Err(why) => {
                    v.error = Some((Page::General, why));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn host_read_rows(
        &self,
        p: &Palette,
        tips: bool,
        row: &super::Environment,
        index: usize,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let folders = row.host_read.as_ref()?;
        let add_id = row.id.clone();
        let mut rows = div().flex().flex_col().child(ui::next_setting_row(
            &format!("environment-host-read-{index}"),
            p,
            false,
            "Host-read folders",
            HOST_READ_DESCRIPTION,
            ui::button(
                &format!("environment-host-read-add-{index}"),
                p,
                "Add folder...",
                enabled,
                self.act(cx, move |v, window, cx| v.pick_host_read(add_id.clone(), window, cx)),
            ),
        )
        .tip(tips, p, vec![
            "The folders are not mounted into the environment. Paste or drop files into a chat to copy them in. If Docker Desktop limits file sharing, allow the folders there too.".into(),
        ]));
        for (i, folder) in folders.iter().enumerate() {
            let id = row.id.clone();
            let path = folder.clone();
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .px(u(10.))
                    .py(u(2.))
                    .child(
                        div()
                            .id(SharedString::from(format!("environment-host-read-path-{index}-{i}")))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(p.muted())
                            .child(folder.clone())
                            .tip(tips, p, vec![folder.clone().into()]),
                    )
                    .child(ui::button(
                        &format!("environment-host-read-remove-{index}-{i}"),
                        p,
                        "Remove",
                        enabled,
                        self.act(cx, move |v, _, cx| {
                            v.change_environment(cmd::ENVIRONMENT_HOST_READ, json!({"id":id,"path":path,"add":false}), cx)
                        }),
                    )),
            );
        }
        Some(rows)
    }

    fn network_join_rows(
        &self,
        p: &Palette,
        tips: bool,
        row: &super::Environment,
        index: usize,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let networks = row.network_joins.as_ref()?;
        let group = ui::next_setting_row(
            &format!("environment-networks-{index}"),
            p,
            tips,
            "Approved network joins",
            if networks.is_empty() { "No networks approved" } else { "Revoking blocks future create and connect requests" },
            div(),
        );
        Some(div().flex().flex_col().child(group).children(networks.iter().enumerate().map(|(i, network)| {
            let id = row.id.clone();
            let network_id = network.id.clone();
            let short_id = network_id.chars().take(12).collect::<String>();
            ui::next_setting_row(
                &format!("environment-network-{index}-{i}"),
                p,
                tips,
                network.name.clone(),
                short_id,
                ui::button(
                    &format!("environment-network-revoke-{index}-{i}"),
                    p,
                    "Revoke",
                    enabled,
                    self.act(cx, move |v, _, cx| {
                        v.change_environment(cmd::ENVIRONMENT_REVOKE_NETWORK, json!({"id":id,"network":network_id}), cx)
                    }),
                ),
            )
        })))
    }

    fn update_environment(&mut self, id: &str, command: &'static str, args: Value, cx: &mut Context<Self>) {
        if self.environment_pending(id, cx).is_some() {
            return;
        }
        let shutdown = match command {
            cmd::ENVIRONMENT_STOP => Some("Stopping..."),
            cmd::ENVIRONMENT_REMOVE => Some("Removing..."),
            _ => None,
        };
        // The container is replaced, so the link breaks as expected.
        let replacing = match command {
            cmd::ENVIRONMENT_UPDATE if args["offeredDigest"] == args["expectedDigest"] => Some("Refreshing…"),
            cmd::ENVIRONMENT_UPDATE => Some("Updating…"),
            cmd::ENVIRONMENT_RECOVER => Some("Recovering…"),
            _ => None,
        };
        let scope = Attachment::capture(&self.models.host);
        let workspace = EnvironmentId::try_from(id.to_owned()).ok().and_then(|id| crate::target_models(&Target::Docker(id), cx));
        let workspace_frozen = workspace.as_ref().is_some_and(|guest| guest.workspace.read(cx).frozen());
        if let Some(guest) = &workspace
            && ((shutdown.is_none() && workspace_frozen)
                || (command == cmd::ENVIRONMENT_START && guest.workspace.read(cx).environment_start.pending()))
        {
            return;
        }
        let name = self.environment_title(id);
        let native = self.models.clone();
        let label = shutdown.or(replacing).unwrap_or(match command {
            cmd::ENVIRONMENT_START => "Starting the guest…",
            cmd::ENVIRONMENT_FORGET => "Forgetting the environment…",
            _ => "Working…",
        });
        begin_environment(&native, id, EnvironmentWork::Pending(label), cx);
        let (ready, saved) = futures::channel::oneshot::channel();
        let workspace = workspace.filter(|_| !workspace_frozen);
        if workspace_frozen {
            let _ = ready.send(Err("The environment workspace is busy.".into()));
        } else if let Some(guest) = &workspace {
            if let Some(label) = shutdown.or(replacing) {
                guest.core.update(cx, |core, cx| {
                    core.expected_shutdown = Some(label);
                    cx.notify();
                });
            }
            guest.workspace.update(cx, |w, cx| {
                w.save_for_maintenance(
                    command,
                    move |result, _| {
                        let _ = ready.send(result);
                    },
                    cx,
                )
            });
        } else {
            let _ = ready.send(Ok(()));
        }
        let id = id.to_owned();
        cx.spawn(async move |_, cx| {
            let saved = saved.await.unwrap_or_else(|_| Err("The environment workspace closed.".into()));
            let reply = match saved {
                Ok(()) => ask::<Environments>(&scope, command, args).await,
                Err(why) if shutdown.is_some() => {
                    let mut args = args;
                    args["workspaceError"] = why.chars().take(500).collect::<String>().into();
                    ask::<Environments>(&scope, command, args).await
                }
                Err(why) => Err(why),
            };
            if let Some(guest) = workspace {
                if replacing.is_some() {
                    // A failed operation shows its own error, and the link says what it is again.
                    guest.core.update(cx, |core, cx| {
                        core.expected_shutdown = None;
                        cx.notify();
                    });
                }
                if shutdown.is_some() && (command != cmd::ENVIRONMENT_REMOVE || reply.is_err()) {
                    guest.core.update(cx, |core, cx| {
                        core.expected_shutdown = None;
                        if command == cmd::ENVIRONMENT_STOP && reply.is_ok() {
                            core.take(
                                crate::dto::CoreState { state: LinkState::Stopped, revision: core.link().revision, ..Default::default() },
                                cx,
                            );
                        }
                        cx.notify();
                    });
                }
                let ws = guest.workspace;
                let host = guest.host;
                if reply.is_err() || !matches!(command, cmd::ENVIRONMENT_REMOVE | cmd::ENVIRONMENT_FORGET) {
                    if let Some(confirmed) = host.pending_removal() {
                        cx.spawn(async move |cx| {
                            if confirmed.await.is_ok() && host.attachment_current() {
                                ws.update(cx, |w, cx| w.thaw(cx));
                            }
                        })
                        .detach();
                    } else if host.attachment_current() {
                        ws.update(cx, |w, cx| {
                            if command == cmd::ENVIRONMENT_START {
                                w.finish_start(reply.as_ref().err().cloned(), cx);
                            }
                            w.thaw(cx);
                        });
                    }
                }
            }
            #[cfg(luna_test)]
            if reply.is_ok() && matches!(command, cmd::ENVIRONMENT_START | cmd::ENVIRONMENT_STOP | cmd::ENVIRONMENT_REMOVE) {
                log::warn!("drive: {command} succeeded");
            }
            cx.update(|cx| finish_environment(&native, &scope, id, name, command, reply, cx));
        })
        .detach();
    }

    fn coordinator_work<'a>(&self, key: &str, cx: &'a App) -> Option<&'a CoordinatorWork> {
        self.models.core.read(cx).coordinator_work.as_ref()?.iter().find(|entry| entry.key() == key)
    }

    fn environment_pending(&self, id: &str, cx: &App) -> Option<&'static str> {
        let name =
            self.environments.as_ref().and_then(|rows| rows.environments.iter().find(|row| row.id == id)).map(|row| row.name.as_str());
        self.models.core.read(cx).environment_pending(id, name)
    }

    fn cancel_create(&mut self, serial: u64, cx: &mut Context<Self>) {
        let scope = Attachment::capture(&self.models.host);
        let Some(revision) = scope.binding().revision else { return };
        self.cancel_download = Some((serial, None));
        let answer = ask::<Value>(&scope, cmd::ENVIRONMENT_CANCEL_CREATE, json!({"serial":serial,"expectedRevision":revision}));
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_ok() && v.cancel_download.as_ref().is_some_and(|(asked, _)| *asked == serial) {
                    // A finished pull answers normally, just like an accepted cancel.
                    v.cancel_download = Some((serial, result.err()));
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn lifecycle(&mut self, row: &super::Environment, revision: u64, command: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.environments.is_none() || self.environment_pending(&row.id, cx).is_some() {
            return;
        }
        let Some(args) = row.lifecycle(revision, command) else { return };
        if matches!(command, cmd::ENVIRONMENT_STOP | cmd::ENVIRONMENT_REMOVE | cmd::ENVIRONMENT_FORGET) {
            let id = row.id.clone();
            let this = cx.weak_entity();
            use crate::dialogs::environment_remove::{self, Action, ForgetEngine};
            let action = if command == cmd::ENVIRONMENT_STOP {
                Action::Stop
            } else if command == cmd::ENVIRONMENT_REMOVE {
                Action::Remove
            } else {
                let Some(resources) = &row.forget_resources else { return };
                let engine = match row.status.as_str() {
                    "Different Docker engine" => ForgetEngine::Other,
                    "Engine unavailable" => ForgetEngine::Unavailable,
                    _ => ForgetEngine::Current,
                };
                Action::Forget { resources: resources.clone(), engine }
            };
            environment_remove::open(
                row.name.clone(),
                row.volume.clone(),
                action,
                move |discard, cx| {
                    let mut args = args;
                    if discard {
                        args["discardLibrary"] = true.into();
                    }
                    let _ = this.update(cx, |v, cx| v.update_environment(&id, command, args, cx));
                },
                window,
                cx,
            );
        } else {
            self.update_environment(&row.id, command, args, cx);
        }
    }

    fn attach_environment(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(rows) = &self.environments else { return };
        if self.environment_pending(&id, cx).is_none()
            && rows.available
            && rows.environments.iter().any(|row| row.id == id && row.can_attach() && row.status == "Running")
        {
            self.change_environment(cmd::ENVIRONMENT_ATTACH, json!({"id":id,"expectedRevision":rows.revision}), cx);
        }
    }

    fn offer_maintenance(&mut self, row: &super::Environment, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((command, args)) = row.intent(revision) else { return };
        if command == cmd::ENVIRONMENT_RECOVER {
            self.update_environment(&row.id, command, args, cx);
            return;
        }
        use crate::dialogs::environment_remove::{self, Action};
        let id = row.id.clone();
        let this = cx.weak_entity();
        let refresh = row.offered_digest == row.digest;
        environment_remove::open(
            row.name.clone(),
            row.volume.clone(),
            Action::Update { refresh },
            move |_, cx| {
                let _ = this.update(cx, |v, cx| v.update_environment(&id, command, args, cx));
            },
            window,
            cx,
        );
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_environment(&mut self, rest: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (action, name) = rest.split_once(' ').unwrap_or((rest, ""));
        match action {
            "create" => {
                self.environment_name.update(cx, |input, cx| input.set_value(name.to_owned(), window, cx));
                self.create_environment(cx);
            }
            "start" | "stop" | "remove" | "forget" => {
                let command = match action {
                    "start" => cmd::ENVIRONMENT_START,
                    "stop" => cmd::ENVIRONMENT_STOP,
                    "forget" => cmd::ENVIRONMENT_FORGET,
                    _ => cmd::ENVIRONMENT_REMOVE,
                };
                if let Some(rows) = &self.environments
                    && let Some(row) = rows.environments.iter().find(|r| r.name == name).cloned()
                {
                    self.lifecycle(&row, rows.revision, command, window, cx);
                }
            }
            "update" | "recover" => {
                if let Some((row, revision)) = self.environments.as_ref().and_then(|rows| {
                    let row = rows.environments.iter().find(|row| row.name == name)?;
                    let (command, _) = row.intent(rows.revision)?;
                    let recover = command == cmd::ENVIRONMENT_RECOVER;
                    ((action == "recover") == recover).then(|| (row.clone(), rows.revision))
                }) {
                    self.offer_maintenance(&row, revision, window, cx);
                }
            }
            "attach" => {
                let id = self
                    .environments
                    .as_ref()
                    .and_then(|rows| rows.environments.iter().find(|row| row.name == name))
                    .map(|row| row.id.clone());
                if let Some(id) = id {
                    self.attach_environment(id, cx);
                }
            }
            "trust-folder" => {
                let id = self.environments.as_ref().and_then(|rows| {
                    rows.environments.iter().find(|row| row.name == name).and_then(|row| EnvironmentId::try_from(row.id.clone()).ok())
                });
                if let Some(id) = id {
                    self.pick_trusted_folder(Target::Docker(id), window, cx);
                }
            }
            "state" => {
                let core = self.models.core.read(cx);
                let (state, work) = (core.link().state, &core.environment_work);
                log::warn!("drive: environment {:?} {state:?} error {:?} work {work:?}", self.environments, self.error)
            }
            _ => return false,
        }
        true
    }

    /// A CLI's status and versions read again (as Settings opens, after Check
    /// now, on `cli://canary`).
    pub(crate) fn refresh_cli(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.refresh_cli_on(&Attachment::capture(&self.models.host), p, cx);
    }

    fn refresh_cli_on(&mut self, scope: &Attachment, p: Provider, cx: &mut Context<Self>) {
        let n = self.clis[slot(p)].status_read.ask();
        self.call_on(scope, Page::Updates, cmd::CLI_STATUS, json!({ "provider": p }), cx, move |v, s: Option<CliStatus>, _| {
            let c = &mut v.clis[slot(p)];
            if c.status_read.take(n) {
                c.status = s;
            }
        });
        self.read_versions(scope, p, cx);
    }

    /// A CLI's versions read again; an answer to an earlier read that comes
    /// back after a later one's is dropped (`Fresh`).
    fn read_versions(&mut self, scope: &Attachment, p: Provider, cx: &mut Context<Self>) {
        let n = self.clis[slot(p)].versions_read.ask();
        self.call_on(scope, Page::Updates, cmd::CLI_VERSIONS, json!({ "provider": p }), cx, move |v, s: Option<CliVersions>, _| {
            let c = &mut v.clis[slot(p)];
            if c.versions_read.take(n) {
                c.versions = s;
            }
        });
    }

    /// A CLI's pass moved (`cli://status`): shown as it comes; its versions
    /// read again once it is done.
    pub fn cli_status(&mut self, payload: Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<CliStatus>(payload) else { return };
        let Some(p) = status.provider else { return };
        let was = self.clis[slot(p)].status.as_ref().is_some_and(CliStatus::passing);
        let done = was && !status.passing();
        self.clis[slot(p)].status = Some(status);
        self.clis[slot(p)].status_read.overtake();
        if done {
            self.read_versions(&Attachment::capture(&self.models.host), p, cx);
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
    pub(crate) fn delivered(&self, id: &str) -> Option<&str> {
        self.delivery.get(id)?.summary.as_deref()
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
            && !self
                .environments
                .as_ref()
                .is_some_and(|rows| rows.environments.iter().any(|row| row.id == id.as_str() && self.guest_for_trust(row, cx).is_ok()))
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

    fn guest_for_trust(&self, row: &super::Environment, cx: &App) -> Result<Models, String> {
        if let Some(label) = self.environment_pending(&row.id, cx) {
            return Err(label.into());
        }
        let guest = EnvironmentId::try_from(row.id.clone())
            .ok()
            .and_then(|id| crate::target_models(&Target::Docker(id), cx))
            .ok_or_else(|| row.provisioning.map_or_else(|| row.status.clone(), |state| state.label().into()))?;
        let link = guest.core.read(cx).link();
        if link.state != LinkState::Up || !guest.host.attachment_current() {
            return Err(link.error.clone().unwrap_or_else(|| "The environment core is not connected.".into()));
        }
        Ok(guest)
    }

    fn refresh_guest_trust(&mut self, cx: &mut Context<Self>) {
        self.watch_guest_links(cx);
        self.ask_missing_offers(cx);
        let reads: HashMap<_, _> = self
            .environments
            .iter()
            .flat_map(|rows| &rows.environments)
            .filter_map(|row| self.guest_for_trust(row, cx).ok().map(|guest| (row.id.clone(), Attachment::capture(&guest.host))))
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
    pub fn check_cli(&mut self, p: Provider, cx: &mut Context<Self>) {
        self.clis[slot(p)].error = None;
        let scope = Attachment::capture(&self.models.host);
        let answer = scope.call(cmd::CLI_UPDATE_NOW, json!({ "provider": p }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                match got {
                    Ok(_) => v.refresh_cli_on(&scope, p, cx),
                    Err(e) => v.clis[slot(p)].error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Roll back: asks first, naming the two versions, when the record keeps
    /// a way back that nothing refuses and a current version is shown.
    pub fn ask_roll_back(&mut self, p: Provider, cx: &mut Context<Self>) {
        let Some(versions) = self.clis[slot(p)].versions.as_ref().filter(|v| v.roll_back_offer().2) else { return };
        let (Some(from), Some(back)) = (versions.current(), versions.way_back.as_ref()) else { return };
        self.ask = Some(Ask::RollBack {
            provider: p,
            from: from.version.clone(),
            to: back.version.clone(),
            scope: Attachment::capture(&self.models.host),
        });
        cx.notify();
    }

    /// The rollback itself, `from` being the version that was current when
    /// it was asked for. The core makes it only while that still is, and says
    /// so when it is not: the versions are read again then, and again after
    /// it went through.
    fn roll_back(&mut self, scope: Attachment, p: Provider, from: String, cx: &mut Context<Self>) {
        self.clis[slot(p)].rolled = None;
        self.clis[slot(p)].rolling = true;
        let answer = ask::<RolledBack>(&scope, cmd::CLI_ROLL_BACK, json!({ "provider": p, "from": from }));
        cx.spawn(async move |this, cx| {
            let got = answer.await;
            let _ = this.update(cx, |v, cx| {
                let moved = match &got {
                    Ok(_) => true,
                    Err(e) => e.contains("look again"),
                };
                v.clis[slot(p)].rolling = false;
                v.clis[slot(p)].rolled = Some(got);
                if moved {
                    v.refresh_cli_on(&scope, p, cx);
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

    fn pick_trusted_folder(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if let Target::Docker(id) = &target {
            let Some(row) = self.environments.as_ref().and_then(|r| r.environments.iter().find(|row| row.id == id.as_str())) else {
                return;
            };
            let Ok(guest) = self.guest_for_trust(row, cx) else { return };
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
            Some(Ask::RollBack { provider, from, scope, .. }) => self.roll_back(scope, provider, from, cx),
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
                .as_ref()
                .and_then(|rows| rows.environments.iter().find(|row| &row.id == id))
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
            .children(
                self.environments
                    .as_ref()
                    .filter(|rows| rows.available || !rows.environments.is_empty() || rows.registry_error.is_some())
                    .map(|_| self.environment_rows(p, tips, width, cx)),
            )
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

    fn environment_rows(&self, p: &Palette, tips: bool, width: f32, cx: &Context<Self>) -> Div {
        let ready = self.environments.as_ref();
        let mut group_rows = div().flex().flex_col().child(group(p, "Environments")).child(ui::setting_row(
            "environment-this-pc",
            p,
            tips,
            "This PC",
            crate::link_label(&self.models, cx),
            div(),
        ));
        if let Some(rows) = ready {
            if let Some(error) = &rows.registry_error {
                group_rows = group_rows.child(ui::alert(p, Tone::Trouble, error.clone()));
            }
            if let Some(error) = &rows.update_error {
                group_rows = group_rows.child(
                    ui::alert(p, Tone::Trouble, format!("Could not check for image updates: {error}"))
                        .selector(|| "environment-update-error".into()),
                );
            }
            if rows.update_busy {
                group_rows = group_rows.child(ui::next_setting_row(
                    "environment-update-busy",
                    p,
                    tips,
                    "Image updates",
                    "Image selection is busy. Check again after the other environment operation finishes.",
                    ui::button(
                        "environment-update-retry",
                        p,
                        "Check again",
                        true,
                        self.act(cx, |v, _, cx| {
                            v.refresh_environment_offers(Attachment::capture(&v.models.host), v.environment_epoch, cx);
                        }),
                    ),
                ));
            }
            if let Some(error) = &rows.status_error {
                group_rows = group_rows.child(ui::next_setting_row(
                    "environment-status-retry-row",
                    p,
                    tips,
                    "Status check",
                    error.clone(),
                    ui::button("environment-status-retry", p, "Check again", true, self.act(cx, |v, _, cx| v.refresh_environments(cx))),
                ));
            }
            for (i, row) in rows.environments.iter().enumerate() {
                let guest = EnvironmentId::try_from(row.id.clone()).ok().and_then(|id| crate::target_models(&Target::Docker(id), cx));
                let connected = guest.as_ref().is_some_and(|g| matches!(g.core.read(cx).link().state, LinkState::Starting | LinkState::Up));
                let id = row.id.clone();
                let update_row = row.clone();
                let revision = rows.revision;
                let pending = self.models.core.read(cx).environment_pending(&id, Some(&row.name));
                let disabled = pending.or_else(|| {
                    if row.checking() {
                        Some("Luna is checking this environment.")
                    } else if row.retry_status() {
                        Some("The status check failed. Luna will retry.")
                    } else if guest.as_ref().is_some_and(|g| g.workspace.read(cx).frozen()) {
                        Some("The environment workspace is busy.")
                    } else {
                        None
                    }
                });
                let offered = row.offered_digest.as_ref();
                let recovering = row.recovery.is_some();
                let refresh = offered.is_some() && offered == row.digest.as_ref();
                let detail = if row.other_engine() {
                    "The recorded engine ID differs from the current one."
                } else if row.removing {
                    "Removal incomplete"
                } else if let Some(provisioning) = row.provisioning {
                    provisioning.label()
                } else if row.recreate {
                    "Remove and create again to enable updates"
                } else if recovering {
                    "Update needs recovery"
                } else if refresh {
                    "Luna core refresh available"
                } else if offered.is_some() {
                    "Image update available"
                } else {
                    ""
                };
                let legacy = matches!(row.provisioning, Some(super::Provisioning::LegacyLayout));
                let attaching =
                    row.status != "Stopped" && guest.as_ref().is_some_and(|g| g.core.read(cx).link().state == LinkState::Starting);
                let attachment = if row.status == "Stopped" || legacy {
                    ""
                } else {
                    guest.as_ref().map_or("Not attached", |g| match g.core.read(cx).link().state {
                        LinkState::Mismatch => row.mismatch_label(),
                        _ => crate::link_label(g, cx),
                    })
                };
                let (summary, control_error) =
                    self.delivery.get(&row.id).map_or((&row.settings_delivery, &row.control_error), |d| (&d.summary, &d.error));
                let volume = if legacy { row.volume.as_str() } else { "" };
                let detail = if let Some(label) = pending {
                    label.to_owned()
                } else if let Some(label) = row.check_label() {
                    label.into()
                } else if attaching && row.status_detail.is_none() {
                    "Connecting…".into()
                } else {
                    [
                        row.status.as_str(),
                        row.status_detail.as_deref().unwrap_or_default(),
                        volume,
                        attachment,
                        detail,
                        summary.as_deref().unwrap_or_default(),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
                };
                let tooltip = |reason: Option<&str>| reason.map(|why| vec![SharedString::from(why.to_owned())]).unwrap_or_default();
                let lifecycle = |command, label: &'static str| {
                    let captured = row.clone();
                    let disabled = disabled.filter(|_| {
                        !(command == cmd::ENVIRONMENT_FORGET && row.status == "Engine unavailable" && row.can_forget() && pending.is_none())
                    });
                    let reason = disabled.or_else(|| {
                        row.lifecycle(revision, command).is_none().then_some(match command {
                            cmd::ENVIRONMENT_START => "The environment must be verified and stopped.",
                            cmd::ENVIRONMENT_STOP => "The environment must be verified and running.",
                            cmd::ENVIRONMENT_REMOVE => "Luna cannot verify that these Docker resources can be removed.",
                            _ => "Luna cannot verify this registration.",
                        })
                    });
                    ui::button(
                        &format!("{command}-{i}"),
                        p,
                        label,
                        reason.is_none(),
                        self.act(cx, move |v, window, cx| v.lifecycle(&captured, revision, command, window, cx)),
                    )
                    .tip(tips && reason.is_some(), p, tooltip(reason))
                };
                let attach_reason = disabled.or_else(|| {
                    if connected {
                        Some("The environment is already connected or connecting.")
                    } else if !rows.available {
                        Some("Docker Desktop is unavailable.")
                    } else if !row.can_attach() || row.status != "Running" {
                        Some("The environment must be verified and running.")
                    } else {
                        None
                    }
                });
                let terminal_reason = disabled.or_else(|| {
                    (row.status != "Running" || !rows.available || !row.can_attach() || row.recreate || row.container_id.is_none())
                        .then_some("The environment must be verified and running.")
                });
                let terminal_args = json!({"id":row.id,"expectedRevision":revision,"containerId":row.container_id});
                let controls = div()
                    .flex()
                    .gap(u(6.))
                    .when(width < 1040., |d| d.flex_col().items_end())
                    .when(!legacy, |d| {
                        d.child(
                            div()
                                .flex()
                                .gap(u(6.))
                                .children(row.intent(revision).map(|_| {
                                    ui::button(
                                        &format!("environment-update-{i}"),
                                        p,
                                        if recovering {
                                            "Recover"
                                        } else if refresh {
                                            "Refresh"
                                        } else {
                                            "Update"
                                        },
                                        disabled.is_none(),
                                        self.act(cx, move |v, window, cx| v.offer_maintenance(&update_row, revision, window, cx)),
                                    )
                                    .tip(tips && disabled.is_some(), p, tooltip(disabled))
                                }))
                                .child(
                                    ui::button(
                                        &format!("environment-attach-{i}"),
                                        p,
                                        "Attach",
                                        attach_reason.is_none(),
                                        self.act(cx, move |v, _, cx| v.attach_environment(id.clone(), cx)),
                                    )
                                    .tip(tips && attach_reason.is_some(), p, tooltip(attach_reason)),
                                )
                                .when(cfg!(all(windows, target_arch = "x86_64")), |d| {
                                    d.child(
                                        ui::button(
                                            &format!("environment-terminal-{i}"),
                                            p,
                                            "Open in Terminal",
                                            terminal_reason.is_none(),
                                            self.act(cx, move |v, _, cx| {
                                                v.call(
                                                    Page::General,
                                                    cmd::ENVIRONMENT_OPEN_TERMINAL,
                                                    terminal_args.clone(),
                                                    cx,
                                                    |_, _: Value, _| {},
                                                );
                                            }),
                                        )
                                        .tip(
                                            tips && terminal_reason.is_some(),
                                            p,
                                            tooltip(terminal_reason),
                                        ),
                                    )
                                }),
                        )
                    })
                    .when(!recovering || row.can_forget(), |d| {
                        d.child(
                            div()
                                .flex()
                                .gap(u(6.))
                                .when(!row.removing && (row.can_attach() || legacy && row.status == "Running"), |d| {
                                    d.child(if row.status == "Running" {
                                        lifecycle(cmd::ENVIRONMENT_STOP, "Stop")
                                    } else {
                                        lifecycle(cmd::ENVIRONMENT_START, "Start")
                                    })
                                })
                                .when(row.removable || !row.can_forget(), |d| {
                                    d.child(lifecycle(cmd::ENVIRONMENT_REMOVE, if row.removing { "Resume removal" } else { "Remove" }))
                                })
                                .when(row.can_forget(), |d| d.child(lifecycle(cmd::ENVIRONMENT_FORGET, "Forget"))),
                        )
                    });
                group_rows =
                    group_rows.child(ui::next_setting_row(&format!("environment-row-{i}"), p, tips, row.name.clone(), detail, controls));
                group_rows = group_rows.children(self.host_read_rows(p, tips, row, i, disabled.is_none() && !row.removing, cx));
                group_rows = group_rows.children(self.network_join_rows(p, tips, row, i, disabled.is_none() && !row.removing, cx));
                if pending.is_none()
                    && let Some(error) = &row.status_read_error
                {
                    group_rows = group_rows.child(
                        ui::alert(p, Tone::Trouble, format!("{} · Could not read status. {error}", row.name))
                            .selector(|| "environment-status-read-error".into()),
                    );
                }
                // A replacement breaks the link and its control on purpose.
                if pending.is_some() || row.checking() {
                    continue;
                }
                let alert =
                    |error: String| ui::alert(p, Tone::Trouble, format!("{} · {error}", row.name)).selector(|| "environment-alert".into());
                if let Some((message, tone)) = self.environment_outcome(&row.id, cx) {
                    group_rows =
                        group_rows.child(ui::alert(p, tone, format!("{} · {message}", row.name)).selector(|| "environment-alert".into()));
                } else if !attaching && let Some(error) = &row.lifecycle_failure {
                    group_rows = group_rows.child(alert(error.clone()));
                }
                if attaching {
                    continue;
                }
                if let Some(error) = &row.refresh_error {
                    group_rows = group_rows.child(alert(format!("Refresh check failed: {error}")));
                }
                if let Some(error) = guest.as_ref().and_then(|g| g.core.read(cx).link().error.as_ref())
                    && (row.status != "Stopped" || guest.as_ref().is_some_and(|g| g.core.read(cx).link().state == LinkState::Down))
                {
                    group_rows = group_rows.child(alert(error.clone()));
                }
                if let Some(error) = control_error
                    && row.status != "Stopped"
                {
                    group_rows = group_rows.child(alert(error.clone()));
                }
            }
        }
        let create = self.coordinator_work(CREATE, cx);
        let pending = self.environment_pending(CREATE, cx);
        let create_reason = if self.models.core.read(cx).coordinator_work.is_none() {
            Some("Checking environment work…")
        } else if !ready.is_some_and(|rows| rows.can_create) {
            Some("Docker Desktop must be available and the registry readable.")
        } else if self.environment_name.read(cx).value().trim().is_empty() {
            Some("Enter an environment name.")
        } else {
            None
        };
        let mut controls = div().flex().items_center().gap(u(6.));
        let cancel_error = create.and_then(|entry| {
            let (serial, error) = self.cancel_download.as_ref()?;
            (*serial == entry.serial && entry.result.is_none()).then_some(error.as_deref()).flatten()
        });
        if let Some(entry) = create.filter(|entry| {
            entry.result.is_none()
                && entry.phase == UpdateProgress::PullingImage
                && self.cancel_download.as_ref().is_none_or(|(serial, error)| *serial != entry.serial || error.is_some())
        }) {
            let serial = entry.serial;
            controls = controls.child(ui::button(
                "environment-cancel-create",
                p,
                "Cancel download",
                true,
                self.act(cx, move |v, _, cx| v.cancel_create(serial, cx)),
            ));
        } else if pending.is_none() {
            controls = controls
                .child(
                    ui::field(p, &self.environment_name, true)
                        .w(u(if width < 720. { 124. } else { 190. }))
                        .relative()
                        .selector(|| "environment-name".into()),
                )
                .child(
                    ui::primary(
                        "environment-create",
                        p,
                        "Create",
                        create_reason.is_none(),
                        self.act(cx, |v, _, cx| v.create_environment(cx)),
                    )
                    .tip(
                        tips && create_reason.is_some(),
                        p,
                        create_reason.map(|why| vec![why.into()]).unwrap_or_default(),
                    ),
                );
        }
        let title = create.filter(|entry| entry.result.is_none()).map_or_else(|| "New environment".into(), |entry| entry.name.clone());
        group_rows = group_rows.child(ui::next_setting_row(
            "environment-create-row",
            p,
            tips,
            title,
            pending.unwrap_or("The first image download is large and may take several minutes."),
            controls,
        ));
        if let Some(error) = cancel_error {
            group_rows = group_rows.child(ui::alert(p, Tone::Trouble, error.to_owned()).selector(|| "environment-cancel-error".into()));
        }
        if pending.is_none()
            && let Some((message, tone)) = self.environment_outcome(CREATE, cx)
        {
            group_rows = group_rows.child(ui::alert(p, tone, message).selector(|| "environment-create-result".into()));
        }
        group_rows
    }

    fn environment_outcome(&self, key: &str, cx: &App) -> Option<(String, Tone)> {
        match self.models.core.read(cx).environment_work.get(key) {
            Some(EnvironmentWork::Canceled) => None,
            Some(EnvironmentWork::Failed { reason, .. }) => Some((reason.clone(), Tone::Trouble)),
            Some(EnvironmentWork::Done(message)) => Some((message.clone(), Tone::Done)),
            _ => {
                let entry = self.coordinator_work(key, cx)?;
                if entry.canceled_download {
                    return None;
                }
                Some(match entry.result.as_ref()? {
                    Ok(()) if key == CREATE => (format!("{} · {}", entry.name, entry.finished_label()), Tone::Done),
                    Ok(()) => (entry.finished_label().into(), Tone::Done),
                    Err(why) if key == CREATE => (format!("{} · {why}", entry.name), Tone::Trouble),
                    Err(why) => (why.clone(), Tone::Trouble),
                })
            }
        }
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
            .children(self.environments.iter().flat_map(|rows| &rows.environments).filter_map(|row| {
                let target = Target::Docker(EnvironmentId::try_from(row.id.clone()).ok()?);
                Some(div().child(ui::fade(p)).child(self.trusted_group(&row.name, target, Some(row), p, tips, cx)))
            }))
    }

    fn trusted_group(
        &self,
        name: &str,
        target: Target,
        row: Option<&super::Environment>,
        p: &Palette,
        tips: bool,
        cx: &Context<Self>,
    ) -> Div {
        let guest = row.and_then(|row| self.guest_trust.get(&row.id));
        let unavailable = row.and_then(|row| self.guest_for_trust(row, cx).err());
        let (key, roots, scope) = match &target {
            Target::ThisPc => (String::new(), self.trusted.as_ref(), Some(Attachment::capture(&self.models.host))),
            Target::Docker(id) => (format!("-{}", id.as_str()), guest.and_then(|g| g.roots.as_ref()), guest.map(|g| g.scope.clone())),
        };
        let progress = row.and_then(|row| self.environment_pending(&row.id, cx).or_else(|| row.check_label())).or_else(|| {
            let guest = crate::target_models(&target, cx)?;
            (row.is_some() && guest.core.read(cx).link().state == LinkState::Starting).then_some("Connecting…")
        });
        let reason = progress
            .map(str::to_owned)
            .or_else(|| unavailable.as_ref().map(|why| format!("Unavailable: {why}")))
            .or_else(|| guest.and_then(|g| g.error.clone()))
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
                hooks.is_some() && unavailable.is_none() && reason.is_none(),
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
        if let (Some(roots), Some(scope), None) = (roots, scope, unavailable) {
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

    fn cli_group(&self, provider: Provider, p: &Palette, tips: bool, cx: &Context<Self>) -> Div {
        let state = &self.clis[slot(provider)];
        let status = state.status.clone();
        let versions = state.versions.clone().unwrap_or_default();
        let passing = status.as_ref().is_some_and(CliStatus::passing);
        let version = versions
            .current()
            .map(|r| r.version.clone())
            .or_else(|| status.as_ref().and_then(|s| s.version.clone()))
            .unwrap_or_else(|| "-".into());
        let key = provider.key();
        let line = status.as_ref().map_or_else(|| "No status yet.".into(), CliStatus::line);
        let (label, desc, open) = versions.roll_back_offer();
        let rollback = ui::button(
            &format!("settings-cli-rollback-{key}"),
            p,
            if state.rolling { "Rolling back...".to_owned() } else { label },
            open && !state.rolling,
            self.act(cx, move |v, _, cx| v.ask_roll_back(provider, cx)),
        )
        .tip(tips, p, vec![desc.into()]);
        let done = state.rolled.as_ref().map(|r| match r {
            Ok(done) => ui::alert(p, Tone::Done, format!("Rolled back {}: {} \u{2192} {}.", provider.label(), done.from, done.to)),
            Err(e) => ui::alert(p, Tone::Trouble, e.clone()),
        });
        let gel = match provider {
            Provider::Claude => ui::Gel::claude(p),
            Provider::Codex => ui::Gel::codex(p),
        };
        let mut group = div()
            .flex()
            .flex_col()
            .gap(u(3.))
            .child(group(p, provider.label()).child(ui::capsule_gel(gel, false, provider.label())))
            .child(ui::setting_row(
                &format!("settings-cli-version-{key}"),
                p,
                tips,
                format!("Version {version}"),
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
                        self.act(cx, move |v, _, cx| v.check_cli(provider, cx)),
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
                    |at| format!("This is the newest version (checked {}).", crate::panels::local_time(at as i64)),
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
                format!("Running since {}, pid {}. {version}", crate::panels::local_time(c.started as i64), c.pid)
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
            .child(note(p, "Luna watches the first three sessions on a new CLI version. Two early failures trigger an automatic rollback. Rolling back uses the previous version and checks its files and minimum supported version. Running sessions keep the version they started with."))
    }

    fn question(&self, ask: Ask, _p: &Palette, cx: &Context<Self>) -> Confirm {
        let (title, body, yes): (String, String, String) = match &ask {
            Ask::RollBack { provider, from, to, .. } => (
                roll_back_title(*provider, from, to),
                format!(
                    "Luna goes back to {to}, the version it kept before {from}. {from} is not installed again while it is the newest \
                     release, only a different one. Sessions already running keep the version they started with."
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
