//! The window's state, as GPUI entities: one model per thing the host tells
//! the window about, updated on the window's thread by the one task that
//! drains the inbox (`deliver`). Views observe the models they show, so a
//! change re-renders only them; nothing polls.

use crate::dto::{CoreState, LinkState, SettingsUnread, ThemePref};
use crate::host::{Host, Message, cmd, event};
use crate::status::Vitals;
use crate::term::TermPane;
use crate::theme::Palette;
use crate::workspace::{ThemeTaken, Workspace};
use gpui::{App, AppContext, Context, Entity, EventEmitter, WeakEntity};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// The line to the core (corelink.rs), as `core://state` tells it.
pub struct CoreLink {
    link: CoreState,
    /// It has been up since this window started: a `starting` after that is
    /// a core being replaced (a restart, or one found again after it let the
    /// window go), not the first one being found.
    was_up: bool,
    /// Counts the cores the panes' sessions were found in, as the page's
    /// `epoch` does (core.store.ts): each `up` that is not the one taken last
    /// starts a new one, and the panes start their sessions over in it.
    epoch: u64,
    /// The last `up` taken: its core's pid and its revision.
    last_up: Option<(u32, u64)>,
    /// A state other than `up` was taken since that one.
    left: bool,
    /// The core cannot read Luna's settings, and starts nothing.
    unread: Option<SettingsUnread>,
    /// Counts what was heard of that, so an answer asked before is dropped.
    unread_heard: u64,
    /// Try again was pressed, and they still do not read.
    unread_tried: bool,
    /// The settings file did not open: why, with the unread file it was for.
    open_failed: Option<(SettingsUnread, String)>,
    pub(crate) environment_work: std::collections::HashMap<String, crate::environments::EnvironmentWork>,
    pub(crate) coordinator_work: Option<Vec<crate::environments::CoordinatorWork>>,
    pub(crate) environment_outcomes: crate::environments::EnvironmentOutcomes,
    pub(crate) environment_watch: Option<gpui::Task<()>>,
    pub(crate) expected_shutdown: Option<&'static str>,
}

impl CoreLink {
    pub fn link(&self) -> &CoreState {
        &self.link
    }

    pub fn was_up(&self) -> bool {
        self.was_up
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The link revision of the `up` this epoch began with: what a core's
    /// events are stamped with (`status::event::stamp`).
    pub fn up_revision(&self) -> Option<u64> {
        self.last_up.map(|(_, revision)| revision)
    }

    pub fn settings_unread(&self) -> Option<&SettingsUnread> {
        self.unread.as_ref()
    }

    pub fn settings_tried(&self) -> bool {
        self.unread_tried
    }

    /// Why Open the file did nothing, while the file it was for is still unread.
    pub fn settings_open_failed(&self) -> Option<&str> {
        self.open_failed.as_ref().filter(|(of, _)| self.unread.as_ref() == Some(of)).map(|(_, why)| why.as_str())
    }

    fn take_settings(&mut self, unread: Option<SettingsUnread>, tried: bool, cx: &mut Context<Self>) {
        self.unread_heard += 1;
        let tried = unread.is_some() && (tried || self.unread_tried);
        if (&unread, tried) != (&self.unread, self.unread_tried) {
            self.unread = unread;
            self.unread_tried = tried;
            cx.notify();
        }
    }

    /// `settings://unread`. None is told once, by a core that starts work
    /// again: a new epoch, so the panes it refused start and whatever it could
    /// not answer is asked for again.
    fn on_settings(&mut self, unread: Option<SettingsUnread>, cx: &mut Context<Self>) {
        let read = unread.is_none();
        self.take_settings(unread, false, cx);
        if read {
            self.epoch += 1;
            cx.emit(NewEpoch);
        }
    }

    /// Takes a state the host reported, from a `core://state` event or as
    /// the answer to `core_state`, unless it is older than the one taken last
    /// (its `revision`): a `down` that lost a race to the `up` after it, or
    /// an answer asked before the event that came first. The views hear of it
    /// only when what they show changed; a new epoch is `NewEpoch`.
    ///
    /// An `up` begins a new epoch unless it is the one taken last: the same
    /// core (pid) and revision, nothing else taken in between. The events in
    /// between may never come: only the latest state waits in the inbox
    /// (host.rs `event::LATEST`), so `up`, `starting`, `up` of another core
    /// can arrive as the last `up` alone. corelink.rs sets a state other than
    /// `up` before every `up`, so an `up` of a newer revision is a core
    /// replaced or found again (`rejoin`, whose output meanwhile never came)
    /// whatever came of the events between. A host that does not count
    /// revisions (0) goes by the pid and the states it did tell.
    pub fn take(&mut self, link: CoreState, cx: &mut Context<Self>) {
        if link.revision < self.link.revision {
            return;
        }
        let was_up = self.was_up || link.state == LinkState::Up;
        let epoch = self.epoch;
        if link.state == LinkState::Up {
            let now = (link.core.as_ref().map_or(0, |c| c.pid), link.revision);
            let same = self
                .last_up
                .is_some_and(|(pid, revision)| !self.left && pid == now.0 && (revision == now.1 || revision == 0 || now.1 == 0));
            if !same {
                self.epoch += 1;
            }
            self.last_up = Some(now);
            self.left = false;
        } else if self.last_up.is_some() {
            self.left = true;
        }
        let changed = !link.shows_as(&self.link) || was_up != self.was_up;
        self.link = link;
        self.was_up = was_up;
        if changed {
            cx.notify();
        }
        if epoch != self.epoch {
            self.coordinator_work = None;
            self.environment_watch = None;
            cx.emit(NewEpoch);
        }
    }
}

/// A new epoch began (`CoreLink::take`): the panes start their sessions
/// over. An event rather than a change to draw, so the views that show the
/// link do not redraw for it.
pub struct NewEpoch;

impl EventEmitter<NewEpoch> for CoreLink {}

#[derive(Clone, Deserialize)]
pub(crate) struct DeliveryChanged {
    pub id: String,
    pub summary: Option<String>,
    pub error: Option<String>,
}
impl EventEmitter<DeliveryChanged> for CoreLink {}

/// The library was laid out in the environment this core is in.
pub(crate) struct LaidOut;
impl EventEmitter<LaidOut> for CoreLink {}
/// An environment said how the Library's hooks stand there.
pub(crate) struct HooksTold;
impl EventEmitter<HooksTold> for CoreLink {}

/// The window's own furniture: for now the theme.
pub struct Shell {
    pref: ThemePref,
    /// The window's appearance is dark: what `System` follows.
    system_dark: bool,
    /// The theme button was pressed this run.
    cycled: bool,
    /// The window is the active one (theme.rs `Palette::active`): true until its
    /// activation changes, which is all the shots' window ever sees of it.
    active: bool,
}

impl Shell {
    pub fn pref(&self) -> ThemePref {
        self.pref
    }

    pub fn dark(&self) -> bool {
        match self.pref {
            ThemePref::System => self.system_dark,
            ThemePref::Light => false,
            ThemePref::Dark => true,
        }
    }

    pub fn palette(&self) -> Palette {
        Palette { active: self.active, ..Palette::of(self.dark()) }
    }

    /// The window was activated or deactivated: what is chosen shows lit or
    /// in gray.
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active != self.active {
            self.active = active;
            cx.notify();
        }
    }

    /// The window's appearance changed (the system's light or dark mode).
    pub fn set_system_dark(&mut self, dark: bool, cx: &mut Context<Self>) {
        if dark != self.system_dark {
            self.system_dark = dark;
            cx.notify();
        }
    }

    /// The theme button: the next theme, in the page's order.
    pub fn cycle(&mut self, cx: &mut Context<Self>) -> ThemePref {
        self.pref = self.pref.next();
        self.cycled = true;
        cx.notify();
        self.pref
    }

    /// The theme the import took from 0.19 (workspace.rs `ThemeTaken`): not
    /// over one chosen with the button meanwhile, whose write the host may
    /// not have had yet when it took 0.19's.
    pub fn take_imported(&mut self, theme: ThemePref, cx: &mut Context<Self>) {
        if !self.cycled && theme != self.pref {
            self.pref = theme;
            cx.notify();
        }
    }
}

/// Every model, and the host they answer to.
#[derive(Clone)]
pub struct Models {
    pub host: Arc<dyn Host>,
    pub core: Entity<CoreLink>,
    pub shell: Entity<Shell>,
    /// The chats, the boards and the sidebar (workspace.rs).
    pub workspace: Entity<Workspace>,
    /// What the status bar and the orphan line show (status/).
    pub status: Entity<Vitals>,
    pub(crate) viewer: Entity<crate::viewer::Viewer>,
    /// The window's own focus, where the keyboard is when no terminal has
    /// it: the window's keys (keys.rs) are bound in its context, which a key
    /// reaches only from something focused inside it.
    pub home: gpui::FocusHandle,
    /// The terminal panes open, for the events about their sessions.
    pub(crate) panes: Rc<RefCell<Vec<WeakEntity<TermPane>>>>,
}

impl Models {
    /// `theme` is the one the person chose last time; `system_dark` the
    /// system's appearance as the window starts.
    pub fn new(host: Arc<dyn Host>, theme: ThemePref, system_dark: bool, cx: &mut App) -> Models {
        let shell = cx.new(|_| Shell { pref: theme, system_dark, cycled: false, active: true });
        Self::with_shell(host, shell, cx.focus_handle(), cx)
    }

    pub(crate) fn with_shell(host: Arc<dyn Host>, shell: Entity<Shell>, home: gpui::FocusHandle, cx: &mut App) -> Models {
        let core = cx.new(|_| CoreLink {
            link: CoreState::default(),
            was_up: false,
            epoch: 0,
            last_up: None,
            left: false,
            unread: None,
            unread_heard: 0,
            unread_tried: false,
            open_failed: None,
            environment_work: Default::default(),
            coordinator_work: None,
            environment_outcomes: Default::default(),
            environment_watch: None,
            expected_shutdown: None,
        });
        let workspace = cx.new(|cx| Workspace::new(host.clone(), core.clone(), cx));
        let panes: Rc<RefCell<Vec<WeakEntity<TermPane>>>> = Rc::default();
        let status = cx.new(|cx| Vitals::new(host.clone(), workspace.clone(), core.clone(), panes.clone(), cx));
        let viewer = cx.new(|cx| crate::viewer::Viewer::new(host.clone(), shell.clone(), workspace.clone(), home.clone(), cx));
        let to = shell.clone();
        cx.subscribe(&workspace, move |_, ThemeTaken(theme), cx| to.update(cx, |s, cx| s.take_imported(*theme, cx))).detach();
        let models = Models { host, core, shell, workspace, status, viewer, home, panes };
        // The work is This PC's core's: an environment's link refuses the question.
        if models.host.offers_environments() && !models.host.session_paths().is_guest() {
            crate::environments::watch_environment_work(&models, cx);
        }
        // An environment's CLIs hear light or dark from the terminal itself.
        // A chat that starts before its core is told is put right once it is.
        if !models.host.session_paths().is_guest() {
            let tells = models.clone();
            cx.subscribe(&models.core, move |_, _: &NewEpoch, cx| tells.tell_theme(cx)).detach();
            let (tells, mut dark) = (models.clone(), models.shell.read(cx).dark());
            cx.observe(&models.shell, move |shell, cx| {
                let now = shell.read(cx).dark();
                if std::mem::replace(&mut dark, now) != now {
                    tells.tell_theme(cx);
                }
            })
            .detach();
        }
        // An environment's core does not come up without its settings.
        if !models.host.session_paths().is_guest() {
            let asks = models.clone();
            cx.subscribe(&models.core, move |_, _: &NewEpoch, cx| asks.ask_settings_unread(false, cx)).detach();
        }
        models
    }

    /// The panes showing `session`, the ones gone let go of.
    pub(crate) fn panes_of(&self, session: &str, cx: &App) -> Vec<Entity<TermPane>> {
        self.all_panes().into_iter().filter(|p| p.read(cx).id() == session).collect()
    }

    /// Every pane open, the ones gone let go of.
    pub(crate) fn all_panes(&self) -> Vec<Entity<TermPane>> {
        let mut panes = self.panes.borrow_mut();
        panes.retain(|p| p.upgrade().is_some());
        panes.iter().filter_map(WeakEntity::upgrade).collect()
    }

    /// Asks for the core's state, as the page does at start. Events keep
    /// coming meanwhile, and the answer may land after some of them: its
    /// revision says whether it is still news (`CoreLink::take`). A window
    /// busy with its first frame while the core came up kept a stale
    /// `starting` without it.
    pub fn ask_core_state(&self, cx: &mut App) {
        let answer = self.host.call(cmd::CORE_STATE, json!({}));
        let core = self.core.clone();
        cx.spawn(async move |cx| match answer.await.and_then(|v| serde_json::from_value::<CoreState>(v).map_err(|e| e.to_string())) {
            Ok(link) => core.update(cx, |c, cx| c.take(link, cx)),
            Err(e) => log::warn!("core_state: {e}"),
        })
        .detach();
    }

    /// Asks the core whether it could read Luna's settings, which it looks
    /// at again to answer: as each epoch begins, and on Try again (`tried`).
    pub fn ask_settings_unread(&self, tried: bool, cx: &mut App) {
        let answer = self.host.call(cmd::SETTINGS_UNREAD, json!({}));
        let core = self.core.clone();
        let heard = core.read(cx).unread_heard;
        cx.spawn(async move |cx| {
            match answer.await.and_then(|v| serde_json::from_value::<Option<SettingsUnread>>(v).map_err(|e| e.to_string())) {
                Ok(unread) => core.update(cx, |c, cx| {
                    if c.unread_heard == heard {
                        c.take_settings(unread, tried, cx);
                    }
                }),
                Err(e) => log::warn!("settings_unread: {e}"),
            }
        })
        .detach();
    }

    /// Opens Luna's settings file, which does not read, in the editor the file
    /// viewer uses. Whatever says that it does not read says why it did not open.
    pub(crate) fn open_unread_settings(&self, cx: &mut App) {
        let Some(unread) = self.core.read(cx).unread.clone().filter(|unread| !unread.gone) else { return };
        self.forget_open_failed(cx);
        let answer = self.host.call(cmd::OPEN_TEXT_FILE_EDITOR, json!({ "path": unread.path }));
        let core = self.core.clone();
        cx.spawn(async move |cx| {
            if let Err(why) = answer.await {
                core.update(cx, |c, cx| {
                    c.open_failed = Some((unread, why));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn forget_open_failed(&self, cx: &mut App) {
        self.core.update(cx, |c, cx| {
            if c.open_failed.take().is_some() {
                cx.notify();
            }
        });
    }

    /// The theme button: the next theme, kept by the host for the next start.
    /// Sent, so the host has the choices in the order they were made.
    pub fn cycle_theme(&self, cx: &mut App) {
        let pref = self.shell.update(cx, |s, cx| s.cycle(cx));
        if let Err(e) = self.host.send(cmd::SET_WINDOW_THEME, json!({ "theme": pref.name() })) {
            log::warn!("set_window_theme: {e}");
        }
    }

    /// Tells the core whether the window is dark (`cmd::FOLLOW_THEME`). One
    /// that is not up is told as it comes up.
    fn tell_theme(&self, cx: &App) {
        if self.core.read(cx).link().state != LinkState::Up {
            return;
        }
        if let Err(e) = self.host.send(cmd::FOLLOW_THEME, json!({ "dark": self.shell.read(cx).dark() })) {
            log::warn!("follow_theme: {e}");
        }
    }

    /// Restart on the core banner: the core's state says how it goes. For
    /// the state the banner shows: one that has moved on since (the core
    /// came back meanwhile) restarts nothing.
    /// Not while an update holds the core (`Vitals::core_held`): the
    /// installer is to replace the one the sessions were stopped in.
    pub fn restart_core(&self, cx: &mut App) {
        if self.status.read(cx).core_held() {
            return log::warn!("core_restart: not while an update is being installed");
        }
        self.restart_core_at(self.core.read(cx).link.revision, cx);
    }

    /// What a restart does to the power rule (`Vitals::rule_canceled`). None
    /// too once the last core has exited for certain: a rule in it went with
    /// it, and the host stops no other in its place.
    pub(crate) fn rule_canceled(&self, cx: &App) -> Option<String> {
        let link = self.core.read(cx).link();
        if link.state == LinkState::Down && link.gone { None } else { self.status.read(cx).rule_canceled() }
    }

    /// Why a restart asked about the core at `revision` does nothing now.
    pub(crate) fn no_restart(&self, revision: u64, cx: &App) -> Option<&'static str> {
        if self.status.read(cx).core_held() {
            Some("Luna is being updated. The update stops what runs your sessions itself, and nothing is restarted here.")
        } else if self.core.read(cx).link().revision != revision {
            Some("What runs your sessions has changed since you were asked, so nothing is restarted. Look at it again.")
        } else {
            None
        }
    }

    /// The same for the state at `revision`, which a question named: the
    /// host leaves the core alone where that is not the state any more.
    pub fn restart_core_at(&self, revision: u64, cx: &mut App) {
        let answer = self.host.call(cmd::CORE_RESTART, json!({ "revision": revision }));
        cx.background_spawn(async move {
            if let Err(e) = answer.await {
                log::warn!("core_restart: {e}");
            }
        })
        .detach();
    }
}

/// Whether the core a start was for runs, of this build or of another: then
/// the start did its work, and what is in the way of the window is the link's
/// to say. A core of this build that cannot be used (it refused, or is
/// another environment's) leaves the start's own error standing.
pub(crate) fn reached(link: &CoreState, cx: &App) -> bool {
    let ours = || crate::target_models(&crate::identity::Target::ThisPc, cx)?.core.read(cx).link().core.clone();
    match link.state {
        LinkState::Up => true,
        LinkState::Mismatch => {
            link.core.as_ref().zip(ours()).is_none_or(|(it, us)| (&it.version, &it.fingerprint) != (&us.version, &us.fingerprint))
        }
        _ => false,
    }
}

/// One message from the inbox, on the window's thread.
pub(crate) fn deliver(models: &Models, message: Message, cx: &mut App) {
    match message {
        Message::Run(f) => f(),
        Message::Toast(place, current) => {
            if current()
                && let Some(owner) = crate::target_models(&place.target(), cx)
            {
                owner.workspace.update(cx, |w, cx| w.open_chat(place.id(), cx));
            }
        }
        Message::Event { name, payload } => on_event(models, &name, payload, cx),
        Message::Scoped { origin, name, payload, current, _reservation } => {
            if current()
                && let Some(scope) = crate::host::Attachment::for_event(&models.host, origin.as_ref())
            {
                if name == event::DOCKER_HELD {
                    crate::dialogs::held::event(payload, scope, cx);
                } else if name == event::HELPER_APPROVAL {
                    crate::dialogs::approval::event(payload, scope, cx);
                } else {
                    on_event(models, &name, payload, cx);
                }
            }
        }
        Message::Request(request) => crate::desktop::on_request(request, &*models.host, cx),
        // The inbox hands these out as the event they stand for.
        Message::Skipped
        | Message::Ready(..)
        | Message::Latest(_)
        | Message::TrustedLatest(_)
        | Message::Attachment(..)
        | Message::Registry(_)
        | Message::Removed(_)
        | Message::Local(..) => {}
    }
}

/// `pty://exit`'s payload, as the window reads it.
#[derive(Deserialize)]
pub(crate) struct PtyExit {
    pub(crate) id: String,
    #[serde(default)]
    generation: u64,
    /// The CLI's exit code; none when the host could not read it.
    #[serde(default)]
    code: Option<u32>,
    #[serde(default)]
    sandbox_unavailable: bool,
}

/// `window://state-saved`'s.
#[derive(Deserialize)]
struct StateSaved {
    seq: u64,
    #[serde(default)]
    error: Option<String>,
}

/// `ui://notify`'s.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CoreNotice {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    chat_id: Option<String>,
}

/// `pty://input-refused`'s.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InputRefused {
    pub(crate) id: String,
    #[serde(default)]
    waiting_kb: u64,
    #[serde(default)]
    power_canceled: bool,
    #[serde(default)]
    power_committed: bool,
    #[serde(default)]
    closing: bool,
}

/// An event from the host, into the model or the panes it is about, or to
/// the desktop's side of the window (desktop.rs).
pub fn on_event(models: &Models, name: &str, payload: Value, cx: &mut App) {
    match name {
        event::DOCKER_HELD => crate::dialogs::held::event(payload, crate::host::Attachment::capture(&models.host), cx),
        event::HELPER_APPROVAL => crate::dialogs::approval::event(payload, crate::host::Attachment::capture(&models.host), cx),
        event::LIBRARY_INCOMING if !models.host.session_paths().is_guest() => {
            crate::panels::incoming(payload["request"].as_str(), payload["pending"].as_u64().map(|n| n as usize), cx)
        }
        event::SETTINGS_CHANGED if !models.host.session_paths().is_guest() => {
            models.status.update(cx, |status, cx| status.read_blocked(cx));
            crate::panels::settings_changed(cx)
        }
        event::SETTINGS_NOT_MADE if !models.host.session_paths().is_guest() => models.workspace.update(cx, |w, cx| w.changes_not_made(cx)),
        event::ENVIRONMENT_DELIVERY => match serde_json::from_value::<DeliveryChanged>(payload) {
            Ok(change) => models.core.update(cx, |_, cx| cx.emit(change)),
            Err(e) => log::warn!("{name}: {e}"),
        },
        event::LIBRARY_HOOKS_TOLD if !models.host.session_paths().is_guest() => models.core.update(cx, |_, cx| cx.emit(HooksTold)),
        event::LIBRARY_LAID_OUT => models.core.update(cx, |_, cx| cx.emit(LaidOut)),
        event::CORE_STATE => match serde_json::from_value::<CoreState>(payload) {
            Ok(link) => models.core.update(cx, |c, cx| c.take(link, cx)),
            Err(e) => log::warn!("{name}: {e}"),
        },
        event::SETTINGS_UNREAD if !models.host.session_paths().is_guest() => {
            match serde_json::from_value::<Option<SettingsUnread>>(payload) {
                Ok(unread) => models.core.update(cx, |c, cx| c.on_settings(unread, cx)),
                Err(e) => log::warn!("{name}: {e}"),
            }
        }
        event::PTY_EXIT => match serde_json::from_value::<PtyExit>(payload) {
            Ok(exit) => {
                let panes = models.panes_of(&exit.id, cx);
                if panes.is_empty() {
                    // No pane to say which spawn runs: the chat rests, and a
                    // pane showing it starts or finds it anew.
                    models.workspace.update(cx, |w, cx| w.on_exit(&exit.id, cx));
                }
                // A pane takes only its own spawn's exit, and then tells the
                // workspace (term/ `TermPane::exited`): an older one's, come
                // late, rests nothing.
                for pane in panes {
                    pane.update(cx, |p, cx| p.on_exit(exit.generation, exit.code, exit.sandbox_unavailable, cx));
                }
            }
            Err(e) => log::warn!("{name}: {e}"),
        },
        event::STATE_SAVED => match serde_json::from_value::<StateSaved>(payload) {
            Ok(saved) => models.workspace.update(cx, |w, cx| w.on_saved(saved.seq, saved.error, cx)),
            Err(e) => log::warn!("{name}: {e}"),
        },
        // Every session was closed for a shutdown of the PC that was taken
        // back: each pane starts its own over, as after a core restart.
        event::START_OVER => {
            for pane in models.all_panes() {
                pane.update(cx, |p, cx| p.start_over(cx));
            }
        }
        event::PTY_INPUT_REFUSED => match serde_json::from_value::<InputRefused>(payload) {
            Ok(refused) => {
                for pane in models.panes_of(&refused.id, cx) {
                    pane.update(cx, |p, cx| {
                        p.on_refused(refused.waiting_kb, refused.closing, refused.power_canceled, refused.power_committed, cx)
                    });
                }
            }
            Err(e) => log::warn!("{name}: {e}"),
        },
        crate::desktop::event::GPU_HINT => match payload.get("text").and_then(Value::as_str) {
            Some(text) => models.workspace.update(cx, |w, cx| w.on_gpu_hint(text.to_owned(), cx)),
            None => log::warn!("{name}: no text"),
        },
        crate::desktop::event::GSYNC_OFFER => match serde_json::from_value(payload) {
            Ok(offer) => models.workspace.update(cx, |w, cx| w.on_gsync_offer(offer, cx)),
            Err(e) => log::warn!("{name}: {e}"),
        },
        // Stamped with the core that sent it (`status::event::stamp`); bare from
        // a test's or the demo's host.
        event::HELPERS => {
            let core = crate::status::event::core_of(&payload);
            let rows = match payload {
                Value::Object(mut o) => o.remove(crate::status::event::ROWS).unwrap_or_default(),
                rows => rows,
            };
            match serde_json::from_value::<Vec<crate::dialogs::rows::Helper>>(rows) {
                Ok(rows) => models.workspace.update(cx, |w, cx| w.on_helpers(rows, core, cx)),
                Err(e) => log::warn!("{name}: {e}"),
            }
        }
        event::PTY_REMOVING => {
            let core = crate::status::event::core_of(&payload);
            let rows = match payload {
                Value::Object(mut o) => o.remove(crate::status::event::ROWS).unwrap_or_default(),
                rows => rows,
            };
            match serde_json::from_value::<Vec<crate::workspace::Removing>>(rows) {
                Ok(rows) => models.workspace.update(cx, |w, cx| w.on_removing(rows, core, cx)),
                Err(e) => log::warn!("{name}: {e}"),
            }
        }
        event::NOTIFY if models.host.binding().target != crate::identity::Target::ThisPc => {}
        event::NOTIFY => match serde_json::from_value::<CoreNotice>(payload) {
            Ok(n) => models.workspace.update(cx, |w, cx| {
                w.on_notice(n.title, n.body, n.chat_id, cx);
            }),
            Err(e) => log::warn!("{name}: {e}"),
        },
        // `cli://status` is the panels' too (their Settings shows each CLI's
        // update pass): both are told.
        n if crate::status::event::ALL.contains(&n) => {
            if crate::panels::event::ALL.contains(&n) {
                crate::panels::on_event(models, n, &payload, cx);
            }
            models.status.update(cx, |s, cx| s.on_event(n, payload, cx))
        }
        _ if crate::panels::event::ALL.contains(&name) => crate::panels::on_event(models, name, &payload, cx),
        _ => crate::desktop::on_event(name, &payload, cx),
    }
}
