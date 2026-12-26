//! What the core says of the environments, and what is asked of it: the list
//! as its registry has it, then one check of each against Docker, then the
//! updates there are for them. A read that fails is asked again by itself,
//! at longer and longer waits.
use super::{
    CREATE, CoordinatorWork, Doing, Environment, EnvironmentGrantsChanged, EnvironmentSettled, EnvironmentWork, Environments, Intent,
    UpdateProgress,
};
use crate::desktop::{Pick, PickKind};
use crate::dialogs::environment::{self, Question};
use crate::dto::LinkState;
use crate::host::Attachment;
use crate::identity::{EnvironmentId, Target};
use crate::models::{CoreLink, DeliveryChanged, Models, NewEpoch};
use crate::panels::{ask, cmd};
use gpui::{App, Context, Subscription, Window};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

const RETRY_FIRST: Duration = Duration::from_secs(3);
const RETRY_MOST: Duration = Duration::from_secs(30);

pub(crate) struct Store {
    pub(super) models: Models,
    /// Whether the updates are looked for too.
    offers: bool,
    pub(super) list: Option<Environments>,
    /// Why the list itself did not read.
    pub(super) unread: Option<String>,
    /// A check has come back: before it nothing is known of Docker.
    pub(super) checked: bool,
    /// What did not work beside the core's own work: a terminal, the
    /// system's folder picker. By environment.
    pub(super) error: Option<(String, String)>,
    // An event can arrive while a slower Docker status read is in flight.
    pub(super) delivery: HashMap<String, DeliveryChanged>,
    epoch: u64,
    check: Option<gpui::Task<()>>,
    status_checks: HashMap<Option<String>, gpui::Task<()>>,
    offers_requested: bool,
    /// The guest link revision an offer was last asked for, by environment:
    /// a mismatch that arrives later asks once more, never in a loop.
    offers_asked: HashMap<String, u64>,
    /// The registry entry an offer was last asked for, by environment, as its
    /// fingerprint: an offer goes with the entry it was made for.
    offers_for: HashMap<String, String>,
    guest_links: HashMap<String, (gpui::EntityId, [Subscription; 2])>,
    /// The one being made, and that it has been made: it has no row before
    /// the list is read again.
    last_making: Option<String>,
    made: Option<String>,
    /// A making has ended and the list was not read since.
    ended: bool,
    /// The making whose download was asked to stop, and why it could not be.
    cancel_download: Option<(u64, Option<String>)>,
    _subs: Vec<Subscription>,
}

/// Docker, as far as the last check could tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Docker {
    Unknown,
    Up,
    /// It may still be starting.
    Waiting,
    Down(String),
}

impl Docker {
    /// The one line over the panel says that it does not answer.
    pub(super) fn silent(&self) -> bool {
        matches!(self, Docker::Waiting | Docker::Down(_))
    }
}

impl Store {
    pub(crate) fn new(models: Models, offers: bool, cx: &mut Context<Self>) -> Store {
        let subs = vec![
            cx.subscribe(&models.shell, |v, _, _: &crate::TargetsChanged, cx| {
                v.watch_guest_links(cx);
                v.ask_missing_offers(cx);
                cx.notify();
            }),
            cx.observe(&models.core, |v, _, cx| {
                if let Some(name) = v.active(cx) {
                    v.last_making = Some(name);
                }
                v.weigh_refusals(cx);
                cx.notify();
            }),
            cx.subscribe(&models.core, |v, _, settled: &EnvironmentSettled, cx| v.settled(settled, cx)),
            cx.subscribe(&models.core, |v, _, change: &DeliveryChanged, cx| {
                v.delivery.insert(change.id.clone(), change.clone());
                cx.notify();
            }),
            cx.subscribe(&models.core, |v, _, _: &EnvironmentGrantsChanged, cx| v.refresh(cx)),
            cx.subscribe(&models.core, |v, _, _: &NewEpoch, cx| {
                v.cancel_download = None;
                v.delivery.clear();
                v.load(cx);
            }),
        ];
        let mut store = Store {
            models,
            offers,
            list: None,
            unread: None,
            checked: false,
            error: None,
            delivery: HashMap::new(),
            epoch: 0,
            check: None,
            status_checks: HashMap::new(),
            offers_requested: false,
            offers_asked: HashMap::new(),
            offers_for: HashMap::new(),
            guest_links: HashMap::new(),
            last_making: None,
            made: None,
            ended: false,
            cancel_download: None,
            _subs: subs,
        };
        if store.models.core.read(cx).link().state == LinkState::Up {
            store.load(cx);
        }
        store
    }

    /// Not bound to a missing connection: read again as each core comes up.
    fn load(&mut self, cx: &mut Context<Self>) {
        if self.models.host.offers_environments() {
            self.list = None;
            self.checked = false;
            self.refresh(cx);
        }
    }

    pub(crate) fn rows(&self) -> &[Environment] {
        self.list.as_ref().map_or(&[], |list| &list.environments)
    }

    /// Whether the list is read: until then an environment is not known to
    /// be gone.
    pub(crate) fn is_read(&self) -> bool {
        self.list.is_some()
    }

    pub(crate) fn row(&self, id: &str) -> Option<&Environment> {
        self.rows().iter().find(|row| row.id == id)
    }

    pub(crate) fn named(&self, name: &str) -> Option<&Environment> {
        self.rows().iter().find(|row| row.name == name)
    }

    pub(super) fn revision(&self) -> u64 {
        self.list.as_ref().map_or(0, |list| list.revision)
    }

    pub(super) fn docker(&self) -> Docker {
        let Some(list) = self.list.as_ref().filter(|_| self.checked) else { return Docker::Unknown };
        match &list.status_error {
            None => Docker::Up,
            Some(why) if why.starts_with("Waiting for Docker Desktop") => Docker::Waiting,
            Some(why) => Docker::Down(why.trim_start_matches("Docker Desktop is unavailable. Start it and retry.").trim().to_owned()),
        }
    }

    /// How This PC's settings and Library got there, as last heard.
    pub(crate) fn delivered(&self, id: &str) -> Option<&str> {
        match self.delivery.get(id) {
            Some(change) => change.summary.as_deref(),
            None => self.row(id)?.settings_delivery.as_deref(),
        }
    }

    /// Why no environment can be made now, if none can.
    pub(super) fn cannot_make(&self, cx: &App) -> Option<String> {
        let core = self.models.core.read(cx);
        if let Some(name) = self.making(cx) {
            Some(format!("One is being made. Wait until {name} is ready."))
        } else if self.docker().silent() {
            Some("Docker Desktop does not answer.".into())
        } else if core.coordinator_work.is_none() || !self.list.as_ref().is_some_and(|list| list.can_create) {
            Some("Luna is still looking at Docker.".into())
        } else {
            None
        }
    }

    /// The environment that is being made, or was and is not listed yet.
    pub(super) fn making(&self, cx: &App) -> Option<String> {
        self.active(cx).or_else(|| self.made.clone())
    }

    fn active(&self, cx: &App) -> Option<String> {
        let core = self.models.core.read(cx);
        if let Some(entry) = self.recorded(CREATE, cx).filter(|entry| entry.result.is_none()) {
            return Some(entry.name.clone());
        }
        match core.environment_work.get(CREATE) {
            Some(EnvironmentWork::Creating(name)) => Some(name.clone()),
            _ => None,
        }
    }

    /// How far the making is, and whether its download may still be stopped.
    pub(super) fn making_step(&self, cx: &App) -> (usize, Option<u64>) {
        let Some(entry) = self.recorded(CREATE, cx).filter(|entry| entry.result.is_none()) else {
            return (if self.made.is_some() { 2 } else { 0 }, None);
        };
        let asked = self.cancel_download.as_ref().is_some_and(|(serial, error)| *serial == entry.serial && error.is_none());
        let stoppable = entry.phase == UpdateProgress::PullingImage && !asked;
        (entry.phase.step(), stoppable.then_some(entry.serial))
    }

    /// Whether the download was asked to stop and still runs, and why it
    /// could not be asked.
    pub(super) fn canceling(&self, cx: &App) -> (bool, Option<&str>) {
        let Some(entry) = self.recorded(CREATE, cx).filter(|entry| entry.result.is_none()) else { return (false, None) };
        let asked = self.cancel_download.as_ref().filter(|(serial, _)| *serial == entry.serial);
        let going = entry.phase == UpdateProgress::CancelingPull
            || entry.phase == UpdateProgress::PullingImage && asked.is_some_and(|(_, error)| error.is_none());
        (going, asked.and_then(|(_, error)| error.as_deref()))
    }

    /// A making that failed, by the name it was asked under, and why.
    pub(super) fn not_made(&self, cx: &App) -> Option<(String, String)> {
        let core = self.models.core.read(cx);
        match core.environment_work.get(CREATE) {
            Some(EnvironmentWork::Failed { name, reason, .. }) => return Some((name.clone(), reason.clone())),
            Some(EnvironmentWork::Pending(_) | EnvironmentWork::Creating(_) | EnvironmentWork::Done(_) | EnvironmentWork::Canceled) => {
                return None;
            }
            None => {}
        }
        let entry = self.recorded(CREATE, cx).filter(|e| !e.canceled_download && core.environment_outcomes.dropped != Some(e.serial))?;
        Some((entry.name.clone(), entry.result.as_ref()?.as_ref().err()?.clone()))
    }

    /// A making that failed and has no environment to show for it: its name,
    /// why, and whether the list was read since. One whose name an
    /// environment had is not such a making: that one was removed.
    pub(super) fn left_nothing(&self, cx: &App) -> Option<(String, String, bool)> {
        self.list.as_ref()?;
        let (name, why) = self.not_made(cx)?;
        let had = self.models.core.read(cx).environment_outcomes.had_row.as_ref() == Some(&name);
        (!had && self.named(&name).is_none()).then(|| (name, why, self.unread.is_none() && !self.ended))
    }

    /// Lets go of a making that failed and left nothing.
    pub(super) fn drop_making(&mut self, name: &str, cx: &mut Context<Self>) {
        self.models.core.update(cx, |core, cx| {
            core.let_go_of_making(name);
            cx.notify();
        });
    }

    pub(super) fn recorded<'a>(&self, key: &str, cx: &'a App) -> Option<&'a CoordinatorWork> {
        self.models.core.read(cx).coordinator_work.as_ref()?.iter().find(|entry| entry.key() == key)
    }

    pub(crate) fn pending(&self, id: &str, cx: &App) -> Option<Doing> {
        self.models.core.read(cx).environment_pending(id, self.row(id).map(|row| row.name.as_str()))
    }

    fn title(&self, id: &str) -> String {
        self.row(id).map_or_else(|| id.to_owned(), |row| row.name.clone())
    }

    fn settled(&mut self, settled: &EnvironmentSettled, cx: &mut Context<Self>) {
        if settled.id == CREATE {
            self.cancel_download = None;
            let canceled = matches!(self.models.core.read(cx).environment_work.get(CREATE), Some(EnvironmentWork::Canceled))
                || self.recorded(CREATE, cx).is_some_and(|entry| entry.canceled_download);
            self.made = self.last_making.take().filter(|_| !canceled && self.not_made(cx).is_none());
            self.ended = true;
        }
        self.delivery.remove(&settled.id);
        if let Some(rows) = &settled.rows
            && let Some(local) = self.list.as_mut().filter(|local| local.revision == rows.revision)
            && let Some(row) = local.environments.iter_mut().find(|r| r.id == settled.id)
        {
            if let Some(current) = rows.environments.iter().find(|r| r.id == settled.id) {
                *row = current.clone();
            } else {
                local.environments.retain(|r| r.id != settled.id);
            }
        }
        self.refresh(cx);
    }

    /// Everything read again.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.epoch += 1;
        self.status_checks.clear();
        self.offers_requested = false;
        self.offers_asked.clear();
        self.offers_for.clear();
        let epoch = self.epoch;
        let scope = Attachment::capture(&self.models.host);
        self.check = Some(cx.spawn(async move |this, cx| {
            let mut delay = RETRY_FIRST;
            loop {
                let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({})).await;
                let next = this.update(cx, |v, cx| {
                    if scope.ensure_current().is_err() || epoch != v.epoch {
                        return false;
                    }
                    let failed = match result {
                        Ok(rows) if rows.registry_error.is_none() => {
                            v.listed(rows, &scope, cx);
                            false
                        }
                        failure => {
                            v.unread = Some(failure.map(|rows| rows.registry_error.unwrap_or_default()).unwrap_or_else(|why| why));
                            true
                        }
                    };
                    cx.notify();
                    failed
                });
                if !matches!(next, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(delay).await;
                delay = (delay * 2).min(RETRY_MOST);
            }
        }));
    }

    fn listed(&mut self, mut rows: Environments, scope: &Attachment, cx: &mut Context<Self>) {
        if let Some(local) = self.list.as_ref().filter(|old| old.revision == rows.revision) {
            rows.available |= local.available;
            rows.can_create |= local.can_create;
            rows.status_error.clone_from(&local.status_error);
            for row in &mut rows.environments {
                if let Some(old) = local.environments.iter().find(|old| old.id == row.id && old.fingerprint == row.fingerprint) {
                    row.keep_check_from(old);
                }
            }
        }
        let ids: Vec<_> = rows.environments.iter().map(|row| row.id.clone()).collect();
        self.list = Some(rows);
        self.unread = None;
        self.made = None;
        self.ended = false;
        if let Some((name, _)) = self.not_made(cx).filter(|(name, _)| self.named(name).is_some()) {
            self.models.core.update(cx, |core, _| core.environment_outcomes.had_row = Some(name));
        }
        if ids.is_empty() {
            self.check_status(None, scope.clone(), cx);
        }
        for id in ids {
            self.check_status(Some(id), scope.clone(), cx);
        }
        self.watch_guest_links(cx);
        self.ask_missing_offers(cx);
    }

    fn check_status(&mut self, id: Option<String>, scope: Attachment, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        self.status_checks.insert(
            id.clone(),
            cx.spawn(async move |this, cx| {
                let mut delay = RETRY_FIRST;
                loop {
                    let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({"checkStatus":true,"id":id})).await;
                    let retry = this.update(cx, |v, cx| {
                        if scope.ensure_current().is_err() || epoch != v.epoch {
                            return false;
                        }
                        let retry = v.take_status(id.as_deref(), result, &scope, cx);
                        cx.notify();
                        retry
                    });
                    if !matches!(retry, Ok(true)) {
                        return;
                    }
                    cx.background_executor().timer(delay).await;
                    delay = (delay * 2).min(RETRY_MOST);
                    if !matches!(this.update(cx, |v, _| epoch == v.epoch), Ok(true)) {
                        return;
                    }
                }
            }),
        );
    }

    /// One check's answer: true where it is to be asked again.
    fn take_status(&mut self, id: Option<&str>, result: Result<Environments, String>, scope: &Attachment, cx: &mut Context<Self>) -> bool {
        let Some(local) = self.list.as_mut() else { return false };
        let answer = match result {
            Ok(rows) if rows.registry_error.is_none() && rows.revision == local.revision => Ok(rows),
            Ok(rows) if rows.registry_error.is_none() => return true,
            Ok(rows) => Err(rows.registry_error.unwrap_or_default()),
            Err(why) => Err(why),
        };
        if let Ok(rows) = &answer {
            local.available = rows.available;
            local.can_create = rows.can_create;
            local.status_error.clone_from(&rows.status_error);
            self.checked = true;
        }
        let answers = id.and_then(|id| guest(id, cx)).is_some_and(|guest| crate::models::reached(guest.core.read(cx).link(), cx));
        let retry = match (id, answer) {
            (Some(id), answer) => {
                let Some(index) = local.environments.iter().position(|row| row.id == id) else { return false };
                match answer {
                    Ok(rows) => {
                        let mut persisted = false;
                        let mut stopped = false;
                        let mut started = false;
                        let checked = rows.environments.into_iter().find(|row| row.id == id);
                        let gone = checked.is_none();
                        if let Some(mut checked) = checked {
                            persisted = checked.lifecycle_failure.is_some();
                            stopped = checked.status == "Stopped";
                            started = checked.status == "Running" && answers;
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
                        self.models.core.update(cx, |core, _| {
                            if let Some(EnvironmentWork::Failed { command, .. }) = core.environment_work.get(id)
                                && (*command == cmd::ENVIRONMENT_STOP && (persisted || gone || stopped)
                                    || *command == cmd::ENVIRONMENT_REMOVE && (persisted || gone)
                                    || *command == cmd::ENVIRONMENT_START && started)
                            {
                                core.environment_work.remove(id);
                            }
                        });
                    }
                    Err(why) => {
                        let row = &mut local.environments[index];
                        row.status_read_error = Some(why);
                        row.status_retry = true;
                    }
                }
                local.environments.get(index).is_some_and(|row| row.id == id && row.retry_status())
            }
            (None, answer) => {
                if let Err(why) = answer {
                    local.available = false;
                    local.can_create = false;
                    local.status_error = Some(why);
                    self.checked = true;
                }
                !local.available
            }
        };
        if self.offers && local.available && !local.environments.is_empty() && !self.offers_requested {
            self.offers_requested = true;
            self.ask_offers(scope.clone(), cx);
        }
        self.watch_guest_links(cx);
        self.ask_missing_offers(cx);
        self.weigh_refusals(cx);
        retry
    }

    /// Lets go of each refusal as work ran that no longer holds: the
    /// environment is stopped, Docker is silent, or its sessions have ended.
    fn weigh_refusals(&mut self, cx: &mut Context<Self>) {
        let silent = self.docker().silent();
        let now: Vec<_> = self
            .rows()
            .iter()
            .map(|row| {
                let running = guest(&row.id, cx).and_then(|guest| guest.status.read(cx).running());
                (row.id.clone(), silent || row.status == "Stopped", running)
            })
            .collect();
        self.models.core.update(cx, |core, cx| {
            for (id, idle, running) in now {
                if core.weigh_refusal(&id, idle, running) {
                    cx.notify();
                }
            }
        });
    }

    /// Looks for updates again.
    pub(super) fn check_offers(&mut self, cx: &mut Context<Self>) {
        self.ask_offers(Attachment::capture(&self.models.host), cx);
    }

    fn ask_offers(&mut self, scope: Attachment, cx: &mut Context<Self>) {
        let epoch = self.epoch;
        // The core works out a mismatch's offer as it answers, so this
        // question covers every link that is one now.
        for (id, revision) in self.mismatches(cx) {
            self.offers_asked.insert(id, revision);
        }
        self.offers_for = self.rows().iter().map(|row| (row.id.clone(), row.fingerprint.clone())).collect();
        cx.spawn(async move |this, cx| {
            let result = ask::<Environments>(&scope, cmd::ENVIRONMENT_LIST, json!({"checkUpdates":true})).await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_err() || epoch != v.epoch {
                    return;
                }
                if let Some(rows) = v.list.as_mut() {
                    let changed = match result {
                        Ok(offers) => rows.merge_offers(offers),
                        Err(why) => {
                            rows.update_error = Some(why);
                            Vec::new()
                        }
                    };
                    // The row is of an older entry than the offer. Its next
                    // status brings the new one, and that asks again.
                    for id in changed {
                        v.check_status(Some(id), scope.clone(), cx);
                    }
                    v.ask_missing_offers(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// An update is offered to a core of another version only where the link
    /// is a mismatch when the offers are asked. One that turns into a
    /// mismatch later, or was one before the offers came back, asks again,
    /// once per link state. So does a row whose registry entry is another than
    /// the one its offer was asked for, once per entry: the offer went with the
    /// old one. While work runs on it the entry changes at every step, and the
    /// list is read again as that ends.
    fn ask_missing_offers(&mut self, cx: &mut Context<Self>) {
        if !self.offers_requested {
            return;
        }
        let missing = self.mismatches(cx).into_iter().any(|(id, revision)| {
            self.offers_asked.get(&id) != Some(&revision) && self.row(&id).is_some_and(|row| row.offered_digest.is_none())
        });
        let changed = |row: &Environment| self.offers_for.get(&row.id) != Some(&row.fingerprint) && self.pending(&row.id, cx).is_none();
        if missing || self.rows().iter().any(changed) {
            self.ask_offers(Attachment::capture(&self.models.host), cx);
        }
    }

    /// The rows whose guest link is a mismatch now, with its revision.
    fn mismatches(&self, cx: &App) -> Vec<(String, u64)> {
        self.rows()
            .iter()
            .filter(|row| self.pending(&row.id, cx).is_none())
            .filter_map(|row| {
                let link = guest(&row.id, cx)?.core.read(cx).link().clone();
                (link.state == LinkState::Mismatch).then(|| (row.id.clone(), link.revision))
            })
            .collect()
    }

    /// Hears of a guest link's change while its environment is listed.
    fn watch_guest_links(&mut self, cx: &mut Context<Self>) {
        let guests: HashMap<_, _> = self.rows().iter().filter_map(|row| Some((row.id.clone(), guest(&row.id, cx)?))).collect();
        self.guest_links.retain(|id, (entity, _)| guests.get(id).is_some_and(|guest| guest.core.entity_id() == *entity));
        for (id, guest) in guests {
            self.guest_links.entry(id.clone()).or_insert_with(|| {
                let link = cx.observe(&guest.core, move |v, _, cx| {
                    let scope = Attachment::capture(&v.models.host);
                    v.check_status(Some(id.clone()), scope, cx);
                    v.ask_missing_offers(cx);
                    cx.notify();
                });
                let sessions = cx.observe(&guest.status, |v, _, cx| v.weigh_refusals(cx));
                (guest.core.entity_id(), [link, sessions])
            });
        }
    }

    fn change(&mut self, command: &'static str, args: Value, cx: &mut Context<Self>) {
        let key = args["id"].as_str().unwrap_or(CREATE).to_owned();
        if self.pending(&key, cx).is_some() {
            return;
        }
        let name = args["name"].as_str().map_or_else(|| self.title(&key), str::to_owned);
        let scope = Attachment::capture(&self.models.host);
        let work = match command {
            cmd::ENVIRONMENT_CREATE => EnvironmentWork::Creating(name.clone()),
            _ => EnvironmentWork::Pending(Doing::of(command).expect("an environment's command")),
        };
        let native = self.models.clone();
        if command == cmd::ENVIRONMENT_CREATE {
            // One that is only half made goes on under its name.
            let had = self.named(&name).map(|row| row.name.clone());
            native.core.update(cx, |core, _| core.environment_outcomes.had_row = had);
        }
        begin(&native, &key, work, cx);
        cx.spawn(async move |_, cx| {
            let reply = ask::<Environments>(&scope, command, args).await;
            cx.update(|cx| finish(&native, &scope, key, name, command, reply, cx));
        })
        .detach();
    }

    /// Makes an environment called `name`, where one can be made now.
    pub(super) fn create(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let ready = !name.is_empty() && self.cannot_make(cx).is_none();
        if ready {
            self.change(cmd::ENVIRONMENT_CREATE, json!({"name":name}), cx);
        }
        ready
    }

    pub(super) fn cancel_create(&mut self, serial: u64, cx: &mut Context<Self>) {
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

    pub(super) fn add_folder(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending(&id, cx).is_some() {
            return;
        }
        let scope = Attachment::capture(&self.models.host);
        let title = format!("A folder {} may read", self.title(&id));
        let pick = Pick { kind: PickKind::Folder, title: Some(title), start: None, filters: Vec::new() };
        let picked = self.models.host.pick(pick, Some(window));
        cx.spawn_in(window, async move |this, cx| {
            let result = picked.await.and_then(|path| {
                scope.ensure_current()?;
                path.map(|path| path.into_os_string().into_string().map_err(|_| "The folder's path is not Unicode.".to_string()))
                    .transpose()
            });
            let _ = this.update(cx, |v, cx| match result {
                Ok(Some(path)) => v.change(cmd::ENVIRONMENT_HOST_READ, json!({"id":id,"path":path,"add":true}), cx),
                Ok(None) => {}
                Err(why) => v.say(id, why, cx),
            });
        })
        .detach();
    }

    pub(super) fn remove_folder(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        self.change(cmd::ENVIRONMENT_HOST_READ, json!({"id":id,"path":path,"add":false}), cx);
    }

    pub(super) fn take_back_network(&mut self, id: String, network: String, cx: &mut Context<Self>) {
        self.change(cmd::ENVIRONMENT_REVOKE_NETWORK, json!({"id":id,"network":network}), cx);
    }

    fn say(&mut self, id: String, why: String, cx: &mut Context<Self>) {
        self.error = Some((id, why));
        cx.notify();
    }

    pub(super) fn open_terminal(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(row) = self.row(id) else { return };
        let args = json!({"id":row.id,"expectedRevision":self.revision(),"containerId":row.container_id});
        let id = id.to_owned();
        let scope = Attachment::capture(&self.models.host);
        let answer = ask::<Value>(&scope, cmd::ENVIRONMENT_OPEN_TERMINAL, args);
        cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |v, cx| {
                if scope.ensure_current().is_ok() {
                    v.error = result.err().map(|why| (id, format!("The terminal did not open. {why}")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Asks for the link to it, where it runs; false where it does not.
    pub(super) fn attach(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let ready = self.row(id).is_some_and(|row| row.can_attach() && row.status == "Running")
            && self.pending(id, cx).is_none()
            && self.list.as_ref().is_some_and(|list| list.available);
        if ready {
            self.change(cmd::ENVIRONMENT_ATTACH, json!({"id":id,"expectedRevision":self.revision()}), cx);
        }
        ready
    }

    /// Starts, stops, removes or forgets it, as it is shown now; all but the
    /// start ask first.
    pub(super) fn lifecycle(&mut self, id: &str, command: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let revision = self.revision();
        let Some(row) = self.row(id).cloned().filter(|_| self.pending(id, cx).is_none()) else { return };
        let Some(args) = row.lifecycle(revision, command) else { return };
        let question = match command {
            cmd::ENVIRONMENT_STOP => Question::Stop,
            cmd::ENVIRONMENT_REMOVE => Question::Remove { volume: row.volume.clone(), again: row.removing },
            cmd::ENVIRONMENT_FORGET => {
                let Some(resources) = row.forget_resources.clone() else { return };
                let engine = match row.status.as_str() {
                    "Different Docker engine" => environment::Engine::Other,
                    "Engine unavailable" => environment::Engine::Unavailable,
                    _ => environment::Engine::Current,
                };
                Question::Forget { resources, engine }
            }
            _ => return self.operate(id, command, args, cx),
        };
        self.asked(&row, question, command, args, window, cx);
    }

    /// Updates it, or finishes an update that broke off: as its button was
    /// drawn, not as the environment has become since. The core refuses what
    /// no longer fits.
    pub(super) fn maintain(&mut self, id: &str, (command, args): Intent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.row(id).cloned() else { return };
        if command == cmd::ENVIRONMENT_RECOVER {
            return self.operate(id, command, args, cx);
        }
        self.asked(&row, Question::Update, command, args, window, cx);
    }

    fn asked(
        &mut self,
        row: &Environment,
        question: Question,
        command: &'static str,
        args: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = row.id.clone();
        let this = cx.weak_entity();
        environment::ask(
            row.name.clone(),
            question,
            move |drop_edits, cx| {
                let mut args = args;
                if drop_edits {
                    args["discardLibrary"] = true.into();
                }
                let _ = this.update(cx, |v, cx| v.operate(&id, command, args, cx));
            },
            window,
            cx,
        );
    }

    fn operate(&mut self, id: &str, command: &'static str, args: Value, cx: &mut Context<Self>) {
        if self.pending(id, cx).is_some() {
            return;
        }
        let doing = Doing::of(command).expect("an environment's command");
        let shutdown = matches!(doing, Doing::Stopping | Doing::Removing);
        // The container is replaced, so the link breaks as expected.
        let replacing = matches!(doing, Doing::Updating | Doing::Finishing);
        let scope = Attachment::capture(&self.models.host);
        let workspace = guest(id, cx);
        let workspace_frozen = workspace.as_ref().is_some_and(|guest| guest.workspace.read(cx).frozen());
        if let Some(guest) = &workspace
            && ((!shutdown && workspace_frozen)
                || (command == cmd::ENVIRONMENT_START && guest.workspace.read(cx).environment_start.pending()))
        {
            return;
        }
        let name = self.title(id);
        let native = self.models.clone();
        begin(&native, id, EnvironmentWork::Pending(doing), cx);
        let (ready, saved) = futures::channel::oneshot::channel();
        let workspace = workspace.filter(|_| !workspace_frozen);
        if workspace_frozen {
            let _ = ready.send(Err("The environment workspace is busy.".into()));
        } else if let Some(guest) = &workspace {
            if shutdown || replacing {
                guest.core.update(cx, |core, cx| {
                    core.expected_shutdown = Some(doing.label());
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
                Ok(()) if command == cmd::ENVIRONMENT_START => start(&scope, &id, args).await,
                Ok(()) => ask::<Environments>(&scope, command, args).await,
                Err(why) if shutdown => {
                    let mut args = args;
                    args["workspaceError"] = why.chars().take(500).collect::<String>().into();
                    ask::<Environments>(&scope, command, args).await
                }
                Err(why) => Err(why),
            };
            if let Some(guest) = workspace {
                if replacing {
                    // A failed operation shows its own error, and the link says what it is again.
                    guest.core.update(cx, |core, cx| {
                        core.expected_shutdown = None;
                        cx.notify();
                    });
                }
                if shutdown && (command != cmd::ENVIRONMENT_REMOVE || reply.is_err()) {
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
            cx.update(|cx| finish(&native, &scope, id, name, command, reply, cx));
        })
        .detach();
    }
}

/// A Start as the list has the environment now, where it changed since its row
/// was read (stopped in Docker, say). A Start deletes and closes nothing, so
/// there is nothing to confirm anew; the core checks for itself whether it can
/// be started. Once only: what changes under this too is for the person.
pub(super) async fn start(scope: &Attachment, id: &str, mut args: Value) -> Result<Environments, String> {
    let reply = ask::<Environments>(scope, cmd::ENVIRONMENT_START, args.clone()).await;
    if !reply.as_ref().is_err_and(|why| why.contains(super::ENVIRONMENT_CHANGED)) {
        return reply;
    }
    let rows = ask::<Environments>(scope, cmd::ENVIRONMENT_LIST, json!({})).await?;
    let Some(row) = rows.environments.iter().find(|row| row.id == id && !row.fingerprint.is_empty()) else { return reply };
    args["expectedRevision"] = rows.revision.into();
    args["fingerprint"] = row.fingerprint.clone().into();
    ask::<Environments>(scope, cmd::ENVIRONMENT_START, args).await
}

/// The window's own side of an environment, by its ID.
pub(super) fn guest(id: &str, cx: &App) -> Option<Models> {
    crate::target_models(&Target::Docker(EnvironmentId::try_from(id.to_owned()).ok()?), cx)
}

fn begin(models: &Models, key: &str, work: EnvironmentWork, cx: &mut App) {
    models.core.update(cx, |core, cx| {
        core.environment_outcomes.begin(key);
        core.environment_work.insert(key.to_owned(), work);
        cx.notify();
    });
}

/// A result nobody has to act on is said once: a panel opened later starts
/// without it.
pub(super) fn forget_done(core: &mut CoreLink) {
    core.environment_work.retain(|_, work| !matches!(work, EnvironmentWork::Done(_) | EnvironmentWork::Canceled));
}

/// What a notice says of work that went well, under the environment's name.
fn finished(command: &str) -> &'static str {
    match command {
        cmd::ENVIRONMENT_CREATE => "Environment created",
        cmd::ENVIRONMENT_ATTACH => "Connection requested",
        cmd::ENVIRONMENT_START => "Environment started",
        cmd::ENVIRONMENT_STOP => "Environment stopped",
        cmd::ENVIRONMENT_REMOVE => "Environment removed",
        cmd::ENVIRONMENT_FORGET => "Environment taken off the list",
        cmd::ENVIRONMENT_HOST_READ => "Folder access changed",
        cmd::ENVIRONMENT_REVOKE_NETWORK => "Network access taken back",
        _ => "Environment updated",
    }
}

fn finish(
    models: &Models,
    scope: &Attachment,
    id: String,
    name: String,
    command: &'static str,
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
        crate::panels::log_failure(command, why);
        reply = Err(why.clone());
    }
    // What the environment tests wait for, whatever words Luna has for it.
    #[cfg(luna_test)]
    match &reply {
        Ok(_) => log::warn!("drive: {command} succeeded"),
        Err(why) if super::held_from_outside(why) => log::warn!("drive: {command} failed, held by a process: {why}"),
        Err(why) if super::held_by_work(why) => log::warn!("drive: {command} failed, held by sessions: {why}"),
        Err(why) => log::warn!("drive: {command} failed: {why}"),
    }
    let removed = name.clone();
    let (outcome, rows) = match reply {
        Ok(rows) if command == cmd::ENVIRONMENT_CREATE && rows.canceled_download => (EnvironmentWork::Canceled, None),
        Ok(mut rows) => {
            // The page itself shows what else came of it.
            let updated = matches!(command, cmd::ENVIRONMENT_UPDATE | cmd::ENVIRONMENT_RECOVER);
            let left = rows.cleanup_notice.take().or_else(|| updated.then(|| "The update is done.".to_owned()));
            (EnvironmentWork::Done(left), rows.registry_error.is_none().then_some(rows))
        }
        Err(reason) => (EnvironmentWork::Failed { name: name.clone(), reason, command }, None),
    };
    if recorded.is_none()
        && current
        && !matches!(outcome, EnvironmentWork::Canceled)
        && (!crate::panels::environments_open(cx)
            || matches!(outcome, EnvironmentWork::Failed { .. })
            || matches!(command, cmd::ENVIRONMENT_REMOVE | cmd::ENVIRONMENT_FORGET))
    {
        let body = match &outcome {
            EnvironmentWork::Done(Some(message)) => message.clone(),
            EnvironmentWork::Failed { reason, .. } => reason.clone(),
            _ => finished(command).to_owned(),
        };
        models.workspace.update(cx, |w, cx| w.on_notice(name, body, None, cx));
    }
    models.core.update(cx, |core, cx| {
        if current {
            if let Some(recorded) = &recorded {
                super::work::report_environment_work(core, &models.workspace.downgrade(), scope, recorded, cx);
            }
            if matches!(outcome, EnvironmentWork::Done(_)) && matches!(command, cmd::ENVIRONMENT_REMOVE | cmd::ENVIRONMENT_FORGET) {
                core.let_go_of_making(&removed);
            }
            core.environment_work.insert(id.clone(), outcome);
        } else {
            core.environment_work.remove(&id);
        }
        cx.emit(EnvironmentSettled { id, rows: rows.filter(|_| current) });
        cx.notify();
    });
}
