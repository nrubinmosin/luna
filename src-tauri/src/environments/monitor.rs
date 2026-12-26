//! One independent control pipe and retry schedule per guest. Heartbeats
//! can veto replacement. Only a fresh decision under admission permits it.
use super::{
    control::{Link, Sealed},
    driver::{Driver, GuestState, ObserveError, LOST},
    seed::{Failure, Revision, Skipped, Snapshot},
    store::{Entry, Store},
    EnvironmentId,
};
use std::collections::HashMap;
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(20);
const BEAT: Duration = Duration::from_secs(4);
const UNKNOWN: &str = "A Docker environment is busy or its state cannot be confirmed.";
// Every check of an idle stop answers with that one sentence; the log says
// which of them it was.
fn unproved(why: &str) -> String {
    crate::log::info("core", &format!("an idle stop was refused: {why}"));
    UNKNOWN.into()
}
const FAILED: &str = "The control observer stopped. Luna will retry.";
const RETRY: Duration = Duration::from_secs(2);
const FIRST_CONTACT_GRACE: Duration = Duration::from_secs(15);
const UNVERIFIED: &str = "Unable to verify guest control. Check Docker Desktop, then look at it in Environments.";
const DESKTOP_UNAVAILABLE: &str = "Docker Desktop is unavailable.";
/// Where Docker is known not to be at fault. Also said once contact is lost.
const NO_CONTACT: &str = "Luna has no contact with this environment. It keeps trying.";

#[derive(Default)]
struct EngineOutage {
    last_available: Option<Instant>,
    first_unavailable: Option<Instant>,
    warned: bool,
}

impl EngineOutage {
    fn available(&mut self, started: Instant) {
        if self.first_unavailable.is_none_or(|first| started >= first) {
            self.last_available = self.last_available.max(Some(started));
            self.first_unavailable = None;
            self.warned = false;
        }
    }

    fn unavailable(&mut self, started: Instant, expected_running: bool) -> Option<&'static str> {
        if self.last_available.is_some_and(|last| started <= last) {
            return None;
        }
        let Some(first) = self.first_unavailable else {
            self.first_unavailable = Some(started);
            return Some("INFO");
        };
        if !self.warned && expected_running && started.saturating_duration_since(first) >= FIRST_CONTACT_GRACE {
            self.warned = true;
            return Some("WARN");
        }
        None
    }
}

// Only the host core's fleet emits the warning. A window relay may describe
// its own closure, but it does not report a second engine outage.
static ENGINE_OUTAGE: LazyLock<Mutex<EngineOutage>> = LazyLock::new(Default::default);

fn engine_unavailable(started: Instant, expected_running: bool) {
    let level = ENGINE_OUTAGE.lock().unwrap_or_else(|e| e.into_inner()).unavailable(started, expected_running);
    if let Some(level) = level {
        crate::log::write(level, "core", "Docker Desktop's Linux engine is unavailable. Luna will retry.");
    }
}

#[derive(Default)]
struct Fleet {
    newer: bool,
    checked: Option<Instant>,
    targets: HashMap<EnvironmentId, Target>,
}

struct Worker {
    commands: mpsc::Sender<Command>,
    thread: std::thread::JoinHandle<()>,
}

#[derive(Default)]
struct Target {
    proxy: Option<super::approvals::Watch>,
    name: String,
    receipt: Vec<u8>,
    report: Arc<Mutex<Observation>>,
    worker: Option<Worker>,
    retry: Option<Instant>,
    delay: Duration,
}

type Decision = Result<Option<Sealed>, String>;
enum Command {
    Wake,
    Closing(u64, crate::power::Pulse, Instant, mpsc::Sender<Closed>),
    Quit(Instant, mpsc::Sender<QuitResult>),
    Check(bool, mpsc::Sender<Decision>),
    WindDown(Instant, mpsc::Sender<Result<(), String>>),
}

#[derive(Default)]
struct Observation {
    pulse: Option<(Instant, crate::power::Pulse)>,
    incompatible: bool,
    mismatch: bool,
    connected: bool,
    was_connected: bool,
    stopped: bool,
    valid_after: Option<Instant>,
    idle_until: Option<Instant>,
    reason: Option<&'static str>,
    first_unverified: Option<Instant>,
    /// A link that had been up was lost, and the retry has not ended.
    missed: bool,
    warned: Option<&'static str>,
    expected_running: bool,
    delivery: Delivery,
}

impl Observation {
    fn row_status(&self, proxy_offline: bool) -> (Option<String>, Option<&'static str>) {
        let summary = (self.connected || matches!(self.delivery.state, DeliveryState::Failed(_))).then(|| self.delivery.summary());
        let proxy = (self.connected && proxy_offline).then_some("Docker proxy unavailable. Luna will retry.");
        (summary, self.reason.or(proxy))
    }

    fn disconnected(&mut self) {
        self.connected = false;
        self.pulse = None;
        self.idle_until = None;
        self.stopped = false;
        self.delivery.disconnect();
    }

    fn failed(&mut self, id: &EnvironmentId, started: Instant, error: &ObserveError, engine_absent: bool, maintenance: bool) {
        if self.valid_after.is_some_and(|t| t >= started) {
            return;
        }
        self.disconnected();
        let contention = matches!(error, ObserveError::Control(why) | ObserveError::Launch(why)
            if matches!(why.as_str(), super::store::BUSY | super::driver::OBSERVATION_CHANGED));
        let starting = contention || matches!(error, ObserveError::Control(why) if why == super::control::CLOSED);
        let reason = match error {
            ObserveError::Launch(why) => {
                if let Some(failure) = Failure::reported(why) {
                    // Report this launch's refusal even if an earlier
                    // live transfer was backing off on the same revision.
                    let waiting_texts = self.delivery.waiting_texts;
                    let mut failed = Delivery { waiting_texts, ..Delivery::default() };
                    let _ = failed.update(Snapshot::current(waiting_texts), |_| Ok(Err(failure)));
                    self.delivery = failed;
                    failure.message()
                } else {
                    reason_for(why)
                }
            }
            // The delivery query retains the last settings error. The
            // environment row shows the current problem, including a loss.
            ObserveError::Control(why) => reason_for(why),
            ObserveError::EngineUnavailable => DESKTOP_UNAVAILABLE,
        };
        let reason = if engine_absent && reason == NO_CONTACT { UNVERIFIED } else { reason };
        self.idle_until = None;
        self.reason = Some(reason);
        let engine_unverified = engine_absent || matches!(error, ObserveError::EngineUnavailable);
        let warning = if maintenance && contention {
            self.reset_contact();
            None
        } else if engine_unverified {
            self.first_unverified = None;
            None
        } else if self.was_connected && !std::mem::replace(&mut self.missed, true) {
            // One answer that did not come is made up for within seconds. The
            // environment's row says at once that its state is not known.
            self.first_unverified = None;
            crate::log::info("core", &format!("guest control for {} was lost: {}. Luna tries again.", id.as_str(), kind(error)));
            None
        } else if starting && !self.was_connected {
            let first = *self.first_unverified.get_or_insert(started);
            (started.saturating_duration_since(first) >= FIRST_CONTACT_GRACE).then_some(reason)
        } else {
            self.first_unverified = None;
            match error {
                ObserveError::Control(why) if why == super::control::INVALID => Some(super::control::INVALID),
                ObserveError::Control(why) if why == super::driver::INVALID_ENGINE_INFO => Some(super::driver::INVALID_ENGINE_INFO),
                ObserveError::Control(why) if why == super::driver::UNSUPPORTED_ENGINE => Some(super::driver::UNSUPPORTED_ENGINE),
                _ => Some(reason),
            }
        };
        self.warn(id, warning, Some(kind(error)));
    }

    fn reset_contact(&mut self) {
        self.was_connected = false;
        self.missed = false;
        self.first_unverified = None;
    }

    fn fresh_idle(&self) -> bool {
        self.stopped || self.idle_until.is_some_and(|until| Instant::now() < until)
    }

    fn set(&mut self, id: &EnvironmentId, started: Instant, idle_for: Option<Duration>, reason: Option<&'static str>) {
        if self.valid_after.is_some_and(|t| t >= started) {
            return;
        }
        self.idle_until = idle_for.map(|duration| started + duration);
        self.was_connected |= self.connected;
        self.first_unverified = None;
        self.missed = false;
        self.warn(id, reason, None);
        self.reason = reason;
    }

    fn warn(&mut self, id: &EnvironmentId, warning: Option<&'static str>, kind: Option<&'static str>) {
        if let Some(why) = warning.filter(|why| Some(*why) != self.warned) {
            let kind = kind.map(|kind| format!(" ({kind})")).unwrap_or_default();
            crate::log::warn("core", &format!("guest control for {}: {why}{kind}", id.as_str()));
        }
        self.warned = warning;
    }
}

impl Target {
    fn report(&self) -> std::sync::MutexGuard<'_, Observation> {
        self.report.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send(&self, command: Command) -> Result<(), String> {
        self.worker.as_ref().ok_or(UNKNOWN)?.commands.send(command).map_err(|_| UNKNOWN.into())
    }

    fn failed(&mut self, id: &EnvironmentId) {
        self.delay = (self.delay * 2).clamp(RETRY, Duration::from_secs(60));
        self.retry = Some(Instant::now() + self.delay);
        let mut report = self.report();
        report.disconnected();
        report.set(id, Instant::now(), None, Some(FAILED));
    }

    fn supervise(&mut self, id: &EnvironmentId, spawn: impl FnOnce() -> std::io::Result<Worker>) {
        if let Some(worker) = &self.worker {
            if !worker.thread.is_finished() {
                if self.report().reason != Some(FAILED) {
                    self.delay = Duration::ZERO
                }
                return;
            }
            self.worker = None;
            self.failed(id);
        }
        if self.retry.is_some_and(|next| Instant::now() < next) {
            return;
        }
        self.retry = None;
        match spawn() {
            Ok(worker) => self.worker = Some(worker),
            Err(_) => self.failed(id),
        }
    }

    fn idle(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| !worker.thread.is_finished()) && self.report().fresh_idle()
    }
}

static FLEET: LazyLock<Mutex<Option<Fleet>>> = LazyLock::new(Default::default);
static SCANNING: Mutex<()> = Mutex::new(());

impl Fleet {
    fn holds(&self) -> bool {
        self.checked.is_none_or(|t| t.elapsed() >= FRESH) || self.targets.values().any(|t| !t.idle())
    }

    fn registry(&mut self, snapshot: Result<Option<Vec<Entry>>, String>) {
        match snapshot {
            Ok(entries) => {
                let newer = entries.is_none();
                if self.newer != newer {
                    self.checked = None;
                }
                self.newer = newer;
                // Even a receipt added and removed between two reads must
                // invalidate a countdown or an outstanding power decision.
                if self.reconcile(entries.unwrap_or_default()) {
                    crate::activity::touch();
                }
            }
            Err(_) => self.checked = None,
        }
    }

    fn reconcile(&mut self, entries: Vec<Entry>) -> bool {
        let mut next = HashMap::new();
        let mut changed = self.checked.is_none();
        for entry in entries {
            if entry.archive() {
                continue;
            }
            let id = entry.record.id.clone();
            let Ok(receipt) = serde_json::to_vec(&entry) else {
                self.checked = None;
                return true;
            };
            changed |= self.targets.get(&id).is_none_or(|t| t.receipt != receipt);
            let mut target = self
                .targets
                .remove(&id)
                .filter(|target| target.receipt == receipt)
                .unwrap_or_else(|| Target { receipt, ..Target::default() });
            let connected = target.report().connected;
            if !connected {
                target.proxy = None;
            } else if entry.layout3() && target.proxy.as_ref().is_none_or(|w| w.finished()) {
                target.proxy = super::approvals::watch(&entry);
            }
            target.name = entry.record.name.as_str().into();
            let report = Arc::clone(&target.report);
            target.supervise(&id, || {
                let (commands, rx) = mpsc::channel();
                let thread = std::thread::Builder::new().name("luna-guest-control".into()).spawn(move || observe(entry, report, rx))?;
                Ok(Worker { commands, thread })
            });
            next.insert(id, target);
        }
        // A leftover target left the fleet or became an archive. Archives
        // carry no activity and must not reset every subsequent countdown.
        changed |= !self.targets.is_empty();
        self.targets = next;
        self.checked = Some(Instant::now());
        changed
    }

    fn checks(&self) -> Result<Checks, String> {
        if self.holds() {
            let read = self.checked.is_some_and(|t| t.elapsed() < FRESH);
            return Err(unproved(if read {
                "an environment gave no fresh proof that it is idle"
            } else {
                "the environments were not read lately"
            }));
        }
        let mut checks = Checks::default();
        for target in self.targets.values() {
            let group = if target.report().connected { &mut checks.live } else { &mut checks.inactive };
            group.push(target.worker.as_ref().ok_or(UNKNOWN)?.commands.clone());
        }
        Ok(checks)
    }
}

#[derive(Default)]
struct Checks {
    inactive: Vec<mpsc::Sender<Command>>,
    live: Vec<mpsc::Sender<Command>>,
}

pub(super) fn watch() {
    if !super::image::environments_enabled() {
        return;
    }
    if super::process::desktop_engine_absent() {
        engine_unavailable(Instant::now(), false);
    }
    *FLEET.lock().unwrap_or_else(|e| e.into_inner()) = Some(Fleet::default());
    refresh();
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(2));
        refresh();
    });
}

pub(super) fn refresh() {
    if FLEET.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return;
    }
    // Serialize only snapshots, never Docker I/O. A late snapshot must
    // not reintroduce a receipt after removal or replacement.
    let _scan = SCANNING.lock().unwrap_or_else(|e| e.into_inner());
    let snapshot = Store::monitored(&crate::paths::data_dir());
    let mut fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    let Some(fleet) = fleet.as_mut() else { return };
    if let Ok(Some(entries)) = &snapshot {
        forget_containers(&mut STARTS.lock().unwrap_or_else(|e| e.into_inner()), entries);
    }
    fleet.registry(snapshot);
}

#[cfg(not(test))]
pub(super) fn shutdown() {
    // Drop the approval pipes only after the control endpoint has had
    // a chance to return an explicit denial to any waiting clients.
    let root = crate::paths::data_dir();
    if FLEET.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return;
    }
    let Ok(Some(entries)) = Store::monitored(&root) else { return };
    use super::driver::sidecar;
    std::thread::scope(|scope| {
        for entry in entries.iter().filter(|e| sidecar::recorded(e)) {
            let path = &root;
            let _ = std::thread::Builder::new().spawn_scoped(scope, move || {
                if sidecar::shutdown(path, entry).is_err() {
                    crate::log::warn("core", &format!("Docker proxy shutdown not confirmed for {}", entry.record.id.as_str()));
                }
            });
        }
    });
    *FLEET.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub(super) fn held() -> bool {
    FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(Fleet::holds)
}

pub(crate) fn diagnostic_connected() -> Option<u64> {
    let fleet = FLEET.try_lock().ok()?;
    let Some(fleet) = fleet.as_ref() else { return Some(0) };
    let mut count = 0;
    for target in fleet.targets.values() {
        count += u64::from(target.report.try_lock().ok()?.connected);
    }
    Some(count)
}

pub(super) fn row_status(id: &EnvironmentId) -> (Option<String>, Option<&'static str>) {
    let (summary, error) = {
        let fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = fleet.as_ref().and_then(|f| f.targets.get(id)) else { return (None, None) };
        let report = target.report();
        report.row_status(target.proxy.as_ref().is_some_and(|p| p.offline()))
    };
    (summary, error.filter(|_| !hushed(id)))
}

/// How long after a replacement or a Start the control error stays hidden:
/// the guest starts its core, so the first minute of failed contact is
/// expected.
const SETTLE: Duration = Duration::from_secs(60);

enum Hush {
    Running,
    Until(Instant),
}

// Keyed by environment: an update changes the receipt, so the fleet
// replaces the target and its observation under the same ID. A leaf lock.
static HUSHED: LazyLock<Mutex<HashMap<EnvironmentId, Hush>>> = LazyLock::new(Default::default);

pub(super) fn hushed(id: &EnvironmentId) -> bool {
    match HUSHED.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
        Some(Hush::Running) => true,
        Some(Hush::Until(end)) => Instant::now() < *end,
        None => false,
    }
}

pub(super) fn settling_for(id: &EnvironmentId) -> Option<Duration> {
    let hushed = HUSHED.lock().unwrap_or_else(|e| e.into_inner());
    match hushed.get(id) {
        Some(Hush::Until(end)) => end.checked_duration_since(Instant::now()),
        _ => None,
    }
}

/// An operation the guest comes back from by itself (Update, Refresh,
/// Recover, Start) begins. Its control error is not shown until `returned`
/// and the settling time pass.
pub(super) fn returning(id: &EnvironmentId) {
    HUSHED.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), Hush::Running);
}

/// The operation ended. A failure shows the error at once; after a success
/// it appears by itself once the guest has had time to come back.
pub(super) fn returned(id: &EnvironmentId, succeeded: bool) {
    settle(id, succeeded.then_some(SETTLE));
}

fn settle(id: &EnvironmentId, grace: Option<Duration>) {
    let end = grace.map(|grace| Instant::now() + grace);
    {
        let mut hushed = HUSHED.lock().unwrap_or_else(|e| e.into_inner());
        match end {
            Some(end) => hushed.insert(id.clone(), Hush::Until(end)),
            None => hushed.remove(id),
        };
    }
    let Some(end) = end else {
        publish(id);
        return;
    };
    let id = id.clone();
    // The observer may sit in a long backoff and say nothing by then.
    std::thread::spawn(move || {
        std::thread::sleep(end.saturating_duration_since(Instant::now()));
        let mut hushed = HUSHED.lock().unwrap_or_else(|e| e.into_inner());
        // A newer operation owns the entry and its own timer.
        if matches!(hushed.get(&id), Some(Hush::Until(newer)) if *newer == end) {
            hushed.remove(&id);
            drop(hushed);
            publish(&id);
        }
    });
}

fn publish(id: &EnvironmentId) {
    loop {
        let told = row_status(id);
        crate::emit::to_ui("environment://delivery", serde_json::json!({"id":id.as_str(),"summary":told.0,"error":told.1}));
        // The observer may have told a newer state before this one went out.
        if row_status(id) == told {
            return;
        }
    }
}

pub(super) fn wind_down(id: &EnvironmentId) -> Result<(), String> {
    let until = Instant::now() + Duration::from_secs(12);
    let (send, recv) = mpsc::channel();
    FLEET
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|f| f.targets.get(id))
        .ok_or(UNKNOWN)?
        .send(Command::WindDown(until, send))?;
    recv.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(|_| UNKNOWN)?
}

pub(super) fn confirm() -> Result<Vec<Sealed>, String> {
    refresh();
    let checks = match FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(fleet) => fleet.checks()?,
        None => return Ok(Vec::new()),
    };
    // The fuller document: whatever changed for either kind of core.
    let revision = || Snapshot::current(true).map(|(doc, _)| doc.revision().clone());
    let before = (!checks.live.is_empty()).then(revision);
    let seals = decide(checks)?;
    if before.is_some_and(|version| version != revision()) || !seals.iter().all(Sealed::valid) {
        return Err(unproved("the settings changed meanwhile, or a seal ran out"));
    }
    Ok(seals)
}

fn decide(checks: Checks) -> Result<Vec<Sealed>, String> {
    // Coreless probes can take longer than a live seal's lease. Keep
    // parallelism within each phase and a single overall deadline.
    let until = Instant::now() + Duration::from_secs(12);
    let mut seals = Vec::new();
    for (live, group) in [(false, checks.inactive), (true, checks.live)] {
        let mut replies = Vec::new();
        for worker in group {
            let (send, recv) = mpsc::channel();
            worker.send(Command::Check(live, send)).map_err(|_| UNKNOWN)?;
            replies.push(recv);
        }
        for answer in replies {
            if let Some(sealed) = answer
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .map_err(|_| unproved("a guest did not answer in time"))??
            {
                seals.push(sealed);
            }
        }
    }
    if seals.iter().all(Sealed::valid) {
        Ok(seals)
    } else {
        Err(unproved("a seal ran out"))
    }
}

pub(super) fn invalidate(id: &EnvironmentId) {
    invalidate_observation(id, false);
}

pub(super) fn begin_maintenance(id: &EnvironmentId) {
    invalidate_observation(id, true);
}

pub(super) fn expect_running(id: &EnvironmentId, running: bool) {
    if let Some(target) = FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f.targets.get(id)) {
        let mut report = target.report();
        report.expected_running = running;
        report.valid_after = Some(Instant::now());
    }
}

fn invalidate_observation(id: &EnvironmentId, maintenance: bool) {
    if let Some(target) = FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f.targets.get(id)) {
        let mut report = target.report();
        if maintenance {
            report.reset_contact();
        }
        report.disconnected();
        report.valid_after = Some(Instant::now());
        let _ = target.send(Command::Wake);
    }
}

/// The environments as the Library's hooks have them.
pub(crate) fn hook_environments() -> Vec<luna_window::shared_hooks::Environment> {
    use luna_window::shared_hooks::{Contact, Environment};
    let entries = Store::snapshot(&crate::paths::data_dir()).unwrap_or_default();
    let fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    let contact = |entry: &Entry| {
        let target = fleet.as_ref().and_then(|f| f.targets.get(&entry.record.id));
        match target.map(|target| target.report()) {
            _ if !entry.layout3() || !super::seed::takes_hooks(entry) => Contact::Old,
            Some(report) if report.connected => Contact::Here,
            Some(report) if report.stopped => Contact::Stopped,
            _ => Contact::Silent,
        }
    };
    let there = entries.iter().filter(|entry| !entry.archive());
    there
        .map(|entry| Environment {
            id: entry.record.id.as_str().into(),
            name: entry.record.name.as_str().into(),
            contact: contact(entry),
            accounts: Vec::new(),
        })
        .collect()
}

/// Each environment that answers is given its hooks now.
pub(crate) fn hooks_changed() {
    let fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    for target in fleet.iter().flat_map(|f| f.targets.values()).filter(|target| target.report().connected) {
        let _ = target.send(Command::Wake);
    }
}

pub(super) fn facts_changed(id: &EnvironmentId) {
    let fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(target) = fleet.as_ref().and_then(|f| f.targets.get(id)).filter(|target| target.report().connected) {
        let _ = target.send(Command::Wake);
    }
}

// Scoped to this coordinator process and immutable container receipt.
// A replacement gets a first contact. A rollback to a seen container
// retains its history even if the worker has been replaced.
#[derive(Default)]
struct History {
    observed: bool,
    recovered: bool,
    uncertain: bool,
}
impl History {
    fn should_start(&self, state: GuestState) -> Result<bool, String> {
        match state {
            GuestState::Live | GuestState::Quit => Ok(false),
            GuestState::QuitPending => Err(super::driver::QUIT_PENDING.into()),
            GuestState::Lost if self.recovered => Err(LOST.into()),
            GuestState::Lost => Ok(true),
            GuestState::Idle if self.uncertain => Err(LOST.into()),
            GuestState::Idle => Ok(!self.observed),
        }
    }

    fn claim(&mut self, state: GuestState) -> Result<(), String> {
        if !self.should_start(state)? {
            return Err(UNKNOWN.into());
        }
        // A clean first contact is serialized by the target lock. Only
        // a Welcome proves this coordinator observed a running core. A
        // recovery with no reply, however, consumes the one attempt.
        if state == GuestState::Lost {
            self.uncertain = true;
            self.recovered = true;
        }
        Ok(())
    }

    fn refused(&mut self, state: GuestState) {
        if state == GuestState::Lost {
            self.uncertain = false;
            self.recovered = false;
        }
    }

    fn live(&mut self) {
        self.observed = true;
        self.uncertain = false;
    }
}

type Histories = HashMap<(EnvironmentId, String), History>;
static STARTS: LazyLock<Mutex<Histories>> = LazyLock::new(Default::default);

/// Drops the history of each container that no receipt names any more, an
/// update's candidate included: a rollback returns only to one still named.
fn forget_containers(starts: &mut Histories, entries: &[Entry]) {
    if starts.is_empty() {
        return;
    }
    let named: std::collections::HashSet<_> = entries
        .iter()
        .flat_map(|e| {
            let candidate = e.update.as_ref().and_then(|j| j.candidate.as_ref());
            e.record.container_id.iter().chain(candidate).map(|c| (&e.record.id, c))
        })
        .collect();
    starts.retain(|(id, container), _| named.contains(&(id, container)));
}

fn history<T>(entry: &Entry, f: impl FnOnce(&mut History) -> T) -> T {
    let key = (entry.record.id.clone(), entry.record.container_id.clone().expect("pinned container"));
    f(STARTS.lock().unwrap_or_else(|e| e.into_inner()).entry(key).or_default())
}

pub(super) fn should_start(entry: &Entry, state: GuestState) -> Result<bool, String> {
    history(entry, |h| h.should_start(state))
}

pub(super) fn claim_start(entry: &Entry, state: GuestState) -> Result<(), String> {
    history(entry, |h| h.claim(state))
}

pub(super) fn refused(entry: &Entry, state: GuestState) {
    history(entry, |h| h.refused(state));
}

pub(super) fn live(entry: &Entry) {
    history(entry, History::live);
}

#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Delivery {
    desired: Option<Revision>,
    applied: Option<Revision>,
    state: DeliveryState,
    library: Option<String>,
    skipped: Skipped,
    /// Which of the two documents its core takes (`seed::takes_waiting_texts`).
    #[serde(skip)]
    waiting_texts: bool,
    #[serde(skip)]
    retry_after: Option<Instant>,
    #[serde(skip)]
    delay: Duration,
}

#[derive(Clone, Default, serde::Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase", tag = "status", content = "reason")]
enum DeliveryState {
    Applied,
    UnsupportedLayout,
    #[default]
    Pending,
    Failed(Failure),
}

impl Delivery {
    fn summary(&self) -> String {
        let mut line = match self.state {
            DeliveryState::Applied => "Settings applied".to_owned(),
            DeliveryState::UnsupportedLayout => return "Settings and the Library reach only an up-to-date environment".to_owned(),
            DeliveryState::Pending => "Settings pending".to_owned(),
            DeliveryState::Failed(error) => format!("Settings failed. {}", error.message()),
        };
        line.push_str(" · ");
        line.push_str(self.library.as_deref().unwrap_or("Library pending"));
        line
    }

    fn disconnect(&mut self) {
        self.library = None;
        self.applied = None;
        if self.state == DeliveryState::Applied {
            self.state = DeliveryState::Pending;
        }
    }

    fn settled(&self) -> bool {
        self.state != DeliveryState::Pending
    }

    fn refresh(&mut self, link: &mut Link) -> Result<(), String> {
        self.update(Snapshot::current(self.waiting_texts), |doc| link.sync(doc))
    }

    fn defer(&mut self, why: Failure) -> DeliveryState {
        self.delay = (self.delay * 2).clamp(Duration::from_secs(30), Duration::from_secs(300));
        self.retry_after = Some(Instant::now() + self.delay);
        DeliveryState::Failed(why)
    }

    fn before_seal(&self) -> Result<(), String> {
        self.settled().then_some(()).ok_or_else(|| unproved("a guest's settings were still on their way"))
    }

    fn update(
        &mut self,
        snapshot: Result<(Snapshot, Skipped), Failure>,
        mut send: impl FnMut(&Snapshot) -> Result<Result<Revision, Failure>, String>,
    ) -> Result<(), String> {
        let (snapshot, skipped) = match snapshot {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.desired = None;
                self.state = DeliveryState::Failed(error);
                return Ok(());
            }
        };
        if self.desired.as_ref() != Some(snapshot.revision()) {
            self.delay = Duration::ZERO;
        } else if self.retry_after.is_some_and(|t| t > Instant::now()) {
            return Ok(());
        }
        self.retry_after = None;
        self.desired = Some(snapshot.revision().clone());
        self.skipped = skipped;
        if self.applied == self.desired {
            self.state = DeliveryState::Applied;
            return Ok(());
        }
        self.applied = None;
        self.state = match send(&snapshot)? {
            Ok(rev) if &rev == snapshot.revision() => {
                self.applied = Some(rev);
                DeliveryState::Applied
            }
            Ok(_) | Err(Failure::Busy) => DeliveryState::Pending,
            Err(why) => self.defer(why),
        };
        Ok(())
    }
}

pub(super) fn delivery(id: &EnvironmentId) -> Delivery {
    let mut delivery = FLEET
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|f| f.targets.get(id))
        .map(|t| t.report().delivery.clone())
        .unwrap_or_default();
    if delivery.state == DeliveryState::UnsupportedLayout {
        return delivery;
    }
    match Snapshot::current(delivery.waiting_texts) {
        Ok((doc, skipped)) => {
            if delivery.desired.as_ref() != Some(doc.revision()) {
                delivery.desired = Some(doc.revision().clone());
                delivery.state = DeliveryState::Pending;
            }
            delivery.skipped = skipped;
        }
        Err(e) => delivery.state = DeliveryState::Failed(e),
    }
    delivery
}

fn poll(
    entry: &Entry,
    link: &mut Option<Link>,
    lane: &mut Option<Lane>,
    delivery: &mut Delivery,
    running: &mut bool,
) -> Result<(bool, Option<crate::power::Pulse>), ObserveError> {
    if !entry.layout3() {
        delivery.state = DeliveryState::UnsupportedLayout;
    }
    if link.is_none() {
        delivery.disconnect();
        *lane = None;
        *link = Driver::observe(entry, true, running)?;
    }
    match link {
        Some(link) => {
            let status = link.status()?;
            if !status.sealed {
                link.environment_facts(entry)?;
            }
            if entry.layout3() && !status.sealed {
                delivery.refresh(link)?;
                delivery.library = if link.takes_library() {
                    let begin = || Lane::to(entry, link.incarnation());
                    library::carry(lane, &entry.record.id, super::coordinator::target_busy, begin);
                    lane.as_ref().and_then(Lane::said)
                } else {
                    Some(super::control::NO_LIBRARY.into())
                };
            }
            let pulse = link.activity(crate::power::epoch(), false)?;
            let quiet = (!entry.layout3() || link.build_matches) && pulse.as_ref().is_some_and(crate::power::Pulse::quiet);
            Ok((status.free() && delivery.settled() && quiet, pulse))
        }
        None => Ok((true, None)),
    }
}

/// Ends the lane for a decision that the guest is idle.
fn settle_library(lane: &mut Option<Lane>) -> Result<(), String> {
    if lane.take().is_none_or(Lane::settle) {
        Ok(())
    } else {
        Err(unproved("a guest's Library was still on its way"))
    }
}

/// What kind of failure it was, for the log: only words of Luna's own.
fn kind(error: &ObserveError) -> &'static str {
    let why = match error {
        ObserveError::EngineUnavailable => return "Docker's engine did not answer",
        ObserveError::Launch(why) if Failure::reported(why).is_some() => return "the settings were refused",
        ObserveError::Launch(why) | ObserveError::Control(why) => why.as_str(),
    };
    match why {
        super::control::TIMED_OUT => "no answer in time",
        super::control::CLOSED => "the relay closed",
        super::control::INVALID => "an invalid reply",
        super::store::BUSY | super::driver::OBSERVATION_CHANGED => "other work had the environment",
        LOST => "its core is gone",
        _ if why.starts_with("Docker command did not finish in time") => "a Docker command took too long",
        _ if why.starts_with("docker exec ") => "docker exec failed",
        _ if why.starts_with("docker ") => "a Docker command failed",
        _ if matches!(error, ObserveError::Launch(_)) => "its core did not start",
        _ => "its state could not be read",
    }
}

// Never echo Docker stderr or any guest-supplied payload to the log or UI.
fn reason_for(error: &str) -> &'static str {
    match error {
        LOST => LOST,
        super::driver::QUIT_PENDING => super::driver::QUIT_PENDING,
        "Guest control needs an update." => "Guest control needs an update.",
        DESKTOP_UNAVAILABLE => DESKTOP_UNAVAILABLE,
        super::driver::EXPOSED => super::driver::EXPOSED,
        super::driver::PAUSED => super::driver::PAUSED,
        why if not_dockers(why) => NO_CONTACT,
        _ => UNVERIFIED,
    }
}

/// The errors known to say nothing of Docker: the guest's relay closed, other
/// work had the environment, or `docker exec` passed on the guest's own word.
fn not_dockers(why: &str) -> bool {
    matches!(why, super::control::CLOSED | super::store::BUSY | super::driver::OBSERVATION_CHANGED) || why.starts_with("docker exec ")
}

fn inactive_delay(id: &EnvironmentId, previous: Duration) -> Duration {
    let stagger = u64::from_str_radix(&id.as_str()[..4], 16).unwrap_or_default() % 15;
    (previous * 2).clamp(Duration::from_secs(60 + stagger), Duration::from_secs(300))
}

#[derive(Default)]
struct Backoff {
    delay: Duration,
    healthy: Option<Instant>,
}

impl Backoff {
    fn success(&mut self, connected: bool) {
        // A peer can evict a just-admitted connection. Only a stable
        // stream of heartbeats or confirmed inactivity clears the delay.
        if !connected || self.healthy.get_or_insert_with(Instant::now).elapsed() >= FRESH {
            *self = Self::default();
        }
    }

    fn failure(&mut self, error: &ObserveError) -> Duration {
        // Retrying a launch, even after a busy writer, repeats the
        // inspection and starts another process. A live sync does neither.
        let limit = if matches!(error, ObserveError::Launch(_)) { 300 } else { 60 };
        self.healthy = None;
        self.delay = (self.delay * 2).clamp(RETRY, Duration::from_secs(limit));
        self.delay
    }
}

/// Neither begun nor sent once the caller has stopped waiting for it.
fn dispatch_wind_down(
    until: Instant,
    settle: impl FnOnce() -> Result<(), String>,
    send: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let in_time = || if Instant::now() < until { Ok(()) } else { Err(UNKNOWN.to_owned()) };
    in_time()?;
    settle()?;
    in_time()?;
    send()
}

fn observe(entry: Entry, report: Arc<Mutex<Observation>>, rx: mpsc::Receiver<Command>) {
    let id = &entry.record.id;
    let pending_candidate = entry.update.as_ref().is_some_and(|journal| journal.candidate.is_none());
    let mut link: Option<Link> = None;
    let mut lane: Option<Lane> = None;
    let mut retry = Backoff::default();
    let mut inactive = Duration::ZERO;
    let mut wait = Duration::ZERO;
    let mut delivery = Delivery { waiting_texts: super::seed::takes_waiting_texts(&entry), ..Delivery::default() };
    let mut running = false;
    let mut published = None;
    loop {
        // Publish the same summary as the initial registry read. Never
        // hold the observation lock while notifying window readers. A newer
        // revision applied is told even where the summary reads as before:
        // Session preview then asks the environment again.
        let current = (row_status(id), delivery.applied.clone());
        if published.as_ref() != Some(&current) {
            let told = &current.0;
            crate::emit::to_ui("environment://delivery", serde_json::json!({"id":id.as_str(),"summary":told.0,"error":told.1}));
            published = Some(current);
        }
        let started;
        let inspected_engine;
        // Stopped containers park until an attachment, registry change
        // or final shutdown probe. Keep the staggered discovery cadence
        // for coreless guests and for update candidates without a receipt.
        let command = if report.lock().unwrap_or_else(|e| e.into_inner()).stopped {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(wait)
        };
        let result = match command {
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(Command::Closing(epoch, before, until, reply)) => {
                report.lock().unwrap_or_else(|e| e.into_inner()).disconnected();
                let quiet = settle_library(&mut lane).is_ok();
                if let Some(mut live) = link.take() {
                    if quiet && Instant::now() < until && delivery.settled() {
                        let sent = Instant::now();
                        if let Ok(Some(now)) = live.activity(epoch, true) {
                            if accepts(&before, &now, epoch, until) {
                                let _ = reply.send(Closed { live, proof: now, sent });
                            }
                        }
                    }
                }
                wait = RETRY;
                continue;
            }
            Ok(Command::Quit(until, reply)) => {
                report.lock().unwrap_or_else(|e| e.into_inner()).disconnected();
                // Quit ends the core whatever it does. A delivery that takes
                // longer is broken off, and finished by the next one.
                let _ = settle_library(&mut lane);
                let result = quit_target(
                    until,
                    link.take(),
                    || Driver::observe(&entry, false, &mut false),
                    |mut live| live.end_sessions(crate::power::epoch(), true).is_ok(),
                );
                let _ = reply.send(result);
                wait = RETRY;
                continue;
            }
            Ok(Command::Check(expected_live, reply)) => {
                // Do not reconnect a lost live link under the last idle
                // heartbeat. Stopped and coreless receipts need a new probe.
                let decision = match (expected_live, link.take()) {
                    (true, Some(mut live)) => settle_library(&mut lane).and_then(|()| {
                        // A local edit can race the last heartbeat. Offer
                        // it before sealing and veto if the writer is busy.
                        if entry.layout3() {
                            delivery.refresh(&mut live).and_then(|()| delivery.before_seal()).and_then(|()| live.seal().map(Some))
                        } else {
                            live.seal().map(Some)
                        }
                    }),
                    (false, None) => Driver::observe(&entry, false, &mut false)
                        .map_err(|_| unproved("a stopped guest could not be looked at"))
                        .and_then(|found| match found {
                            None => Ok(None),
                            Some(_) => Err(unproved("a guest taken for stopped runs")),
                        }),
                    _ => Err(unproved("the link to a guest was lost")),
                };
                if !matches!(decision, Ok(None)) {
                    report.lock().unwrap_or_else(|e| e.into_inner()).disconnected();
                    wait = RETRY;
                }
                let _ = reply.send(decision);
                continue;
            }
            Ok(Command::WindDown(until, reply)) => {
                let send = || link.take().ok_or_else(|| UNKNOWN.to_owned()).and_then(|mut live| live.wind_down());
                let _ = reply.send(dispatch_wind_down(until, || settle_library(&mut lane), send));
                wait = RETRY;
                report.lock().unwrap_or_else(|e| e.into_inner()).disconnected();
                continue;
            }
            command => {
                if super::coordinator::frozen() {
                    wait = Duration::from_millis(250);
                    continue;
                }
                if matches!(command, Ok(Command::Wake)) {
                    // A UI reattachment must not tear down a live control pipe.
                    inactive = Duration::ZERO;
                }
                started = Instant::now();
                let previous = link.is_some();
                inspected_engine = !previous && (entry.record.container_id.is_some() || entry.update.is_some());
                let result = poll(&entry, &mut link, &mut lane, &mut delivery, &mut running);
                if result.is_ok() && !previous && link.is_some() {
                    crate::log::info("core", &format!("guest control connected for {}", id.as_str()));
                }
                result
            }
        };
        let engine_absent = match &result {
            Err(ObserveError::Control(why) | ObserveError::Launch(why)) if why == super::control::CLOSED || why.starts_with("docker ") => {
                // Invalidate the heartbeat before waiting for a possible
                // Desktop stop. No lock is held during the endpoint probe.
                report.lock().unwrap_or_else(|e| e.into_inner()).disconnected();
                super::process::wait_for_desktop_engine_stop()
            }
            _ => false,
        };
        let maintenance = result.is_err() && (hushed(id) || super::coordinator::target_busy(id));
        let mut record = report.lock().unwrap_or_else(|e| e.into_inner());
        if record.valid_after.is_some_and(|at| at >= started) {
            // A link takes other locks as it goes, so never under this one.
            drop(record);
            if result.is_err() {
                (link, lane) = (None, None);
            }
            wait = RETRY;
            continue;
        }
        match result {
            Ok((idle, pulse)) => {
                let moved = record.connected != link.is_some()
                    || record.reason.is_some()
                    || record.pulse.as_ref().map(|(_, p)| p.stamp) != pulse.as_ref().map(|p| p.stamp);
                record.pulse = pulse.map(|p| (started, p));
                record.incompatible = link.as_ref().is_some_and(|l| !l.supports_power());
                record.mismatch = entry.layout3() && link.as_ref().is_some_and(|l| !l.build_matches);
                record.connected = link.is_some();
                retry.success(record.connected);
                inactive = if link.is_some() { Duration::ZERO } else { inactive_delay(id, inactive) };
                wait = inactive.max(BEAT);
                record.delivery = delivery.clone();
                record.stopped = !running && !pending_candidate;
                if inspected_engine {
                    record.expected_running = running;
                }
                record.set(id, started, idle.then_some(inactive + FRESH), None);
                drop(record);
                if inspected_engine {
                    ENGINE_OUTAGE.lock().unwrap_or_else(|e| e.into_inner()).available(started);
                }
                if moved {
                    crate::activity::touch();
                }
            }
            Err(error) => {
                record.failed(id, started, &error, engine_absent, maintenance);
                record.expected_running |= inspected_engine && running;
                let expected_running = record.expected_running;
                drop(record);
                if engine_absent || matches!(error, ObserveError::EngineUnavailable) {
                    engine_unavailable(started, expected_running);
                }
                (link, lane) = (None, None);
                wait = retry.failure(&error);
                crate::activity::touch();
            }
        }
    }
}

mod library;
use library::Lane;
pub(super) use library::{settle_for_maintenance, Gate};
mod power;
use power::{accepts, quit_target, Closed, QuitResult};
pub(crate) use power::{add_activity, quit_all, wake_links, Barrier};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_guest_control_observation_has_a_bounded_grace() {
        let id = super::super::fresh_id();
        let now = Instant::now();
        let mut report = Observation::default();
        let busy = ObserveError::Control(super::super::store::BUSY.into());
        report.failed(&id, now, &busy, false, false);
        assert_eq!(report.warned, None);
        assert_eq!(report.reason, Some(NO_CONTACT));
        assert!(!report.fresh_idle());
        report.failed(&id, now + FIRST_CONTACT_GRACE, &busy, false, false);
        assert_eq!(report.warned, Some(NO_CONTACT));
        report.set(&id, now, None, Some(LOST));
        assert_eq!(report.warned, Some(LOST));
        report.connected = true;
        report.set(&id, now, None, None);
        report.disconnected();
        report.failed(&id, now, &busy, false, false);
        assert_eq!((report.warned, report.reason), (None, Some(NO_CONTACT)));
        report.failed(&id, now, &busy, false, false);
        assert_eq!(report.warned, Some(NO_CONTACT));
        let mut report = Observation::default();
        report.failed(&id, now, &ObserveError::Control("Invalid guest control response.".into()), false, false);
        assert_eq!(report.warned, Some(super::super::control::INVALID));
    }

    #[test]
    fn guest_maintenance_hushes_contention_and_resets_startup_grace() {
        let id = super::super::fresh_id();
        let now = Instant::now();
        let mut report = Observation { was_connected: true, ..Default::default() };
        let busy = ObserveError::Control(super::super::store::BUSY.into());
        report.failed(&id, now, &busy, false, true);
        assert_eq!(report.warned, None);
        report.failed(&id, now, &busy, false, false);
        assert_eq!(report.warned, None);
        report.failed(&id, now + FIRST_CONTACT_GRACE, &busy, false, false);
        assert_eq!(report.warned, Some(NO_CONTACT));
        for hard in [super::super::control::INVALID, super::super::driver::INVALID_ENGINE_INFO, super::super::driver::UNSUPPORTED_ENGINE] {
            report.failed(&id, now, &hard.to_owned().into(), false, true);
            assert_eq!(report.warned, Some(hard));
        }
    }

    #[test]
    fn guest_control_reports_an_unexplained_loss_when_desktop_is_present() {
        let id = super::super::fresh_id();
        let now = Instant::now();
        let mut report = Observation { was_connected: true, ..Default::default() };
        let closed = ObserveError::Control(super::super::control::CLOSED.into());
        report.first_unverified = Some(now);
        report.failed(&id, now, &closed, true, false);
        assert_eq!(report.reason, Some(UNVERIFIED));
        assert_eq!(report.warned, None);
        assert_eq!(report.first_unverified, None);
        // A pipe can exist before engine requests work. The outage keeps
        // the same grace through that transition.
        report.failed(&id, now, &ObserveError::EngineUnavailable, false, false);
        assert_eq!(report.reason, Some(DESKTOP_UNAVAILABLE));
        assert_eq!(report.warned, None);
        report.failed(&id, now + FIRST_CONTACT_GRACE, &ObserveError::EngineUnavailable, false, false);
        assert_eq!(report.warned, None);
        for warned in [None, Some(NO_CONTACT)] {
            report.failed(&id, now, &closed, false, false);
            assert_eq!(report.warned, warned);
        }
    }

    /// The row says it at once. The log warns once the retry has failed too, and
    /// again of the next loss.
    #[test]
    fn one_missed_answer_of_a_link_that_was_up_is_no_warning() {
        let id = super::super::fresh_id();
        let now = Instant::now();
        let slow = ObserveError::Control(super::super::control::TIMED_OUT.into());
        let mut report = Observation { connected: true, ..Default::default() };
        for _ in 0..2 {
            report.connected = true;
            report.set(&id, now, Some(FRESH), None);
            assert_eq!((report.warned, report.reason), (None, None));
            report.failed(&id, now, &slow, false, false);
            assert_eq!((report.warned, report.reason), (None, Some(UNVERIFIED)));
            assert!(!report.connected && !report.fresh_idle() && report.row_status(false).1.is_some());
            report.connected = true;
            report.set(&id, now, Some(FRESH), None);
            assert_eq!(report.warned, None, "the retry was answered");
        }
        report.failed(&id, now, &slow, false, false);
        report.failed(&id, now, &slow, false, false);
        assert_eq!(report.warned, Some(UNVERIFIED));
        let log = std::fs::read_to_string(crate::log::path()).unwrap();
        let mine: Vec<_> = log.lines().filter(|line| line.contains(id.as_str())).collect();
        assert_eq!(mine.iter().filter(|line| line.contains(" WARN ")).count(), 1, "{mine:?}");
        assert!(mine.iter().all(|line| line.contains("no answer in time")), "{mine:?}");
    }

    #[test]
    fn the_log_names_each_kind_of_failure_in_words_of_its_own() {
        use super::super::control::{CLOSED, INVALID, TIMED_OUT};
        let told = "docker exec failed (exit code: 1): from-the-guest";
        for (why, said) in [
            (TIMED_OUT, "no answer in time"),
            (CLOSED, "the relay closed"),
            (INVALID, "an invalid reply"),
            (told, "docker exec failed"),
            ("from-the-guest", "its state could not be read"),
        ] {
            assert_eq!(kind(&ObserveError::Control(why.into())), said);
        }
        assert_eq!(kind(&ObserveError::Launch("from-the-guest".into())), "its core did not start");
        assert_eq!(kind(&ObserveError::EngineUnavailable), "Docker's engine did not answer");
    }

    /// The heartbeat, and with it every power decision, comes in its time
    /// whatever the guest's Library is at.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_library_that_does_not_end_holds_up_no_heartbeat() {
        let mut entry = super::super::driver::test_creation_entry("slow");
        entry.sidecar = Some(super::super::store::Sidecar::new());
        assert!(entry.layout3());
        let (begun, turns) = mpsc::channel();
        let (release, wait) = mpsc::channel::<()>();
        let stuck = Lane::start("slow", move |gate| {
            let _crossing = gate.enter();
            begun.send(()).unwrap();
            let _ = wait.recv();
            Ok("Library applied".into())
        });
        let (mut link, mut lane) = (Some(super::super::control::tests::answering(crate::power::epoch())), Some(stuck.unwrap()));
        let asked = Instant::now();
        let (_, pulse) = poll(&entry, &mut link, &mut lane, &mut Delivery::default(), &mut false).unwrap();
        assert!(pulse.is_some() && link.is_some());
        assert!(asked.elapsed() < Duration::from_secs(5));
        turns.recv_timeout(Duration::from_secs(10)).expect("the Library had its turn");
        assert!(settle_library(&mut lane).is_err() && lane.is_none(), "it may be writing, so the guest is not taken for idle");
        drop(release);
    }

    #[test]
    fn docker_is_left_out_only_where_it_is_known_not_to_be_at_fault() {
        for docker in [
            "Docker command did not finish in time (container inspect, limit 15s)",
            "docker container failed (exit code: 1): no such container",
            super::super::driver::INVALID_ENGINE_INFO,
            super::super::driver::UNSUPPORTED_ENGINE,
            "invalid Docker response",
            "an error nobody listed",
        ] {
            assert_eq!(reason_for(docker), UNVERIFIED, "{docker}");
        }
        for other in [
            super::super::control::CLOSED,
            super::super::store::BUSY,
            super::super::driver::OBSERVATION_CHANGED,
            "docker exec failed (exit code: 1): the guest core does not match",
        ] {
            assert_eq!(reason_for(other), NO_CONTACT, "{other}");
        }
        for own in [super::super::driver::EXPOSED, super::super::driver::PAUSED] {
            assert_eq!(reason_for(own), own);
        }
    }

    #[test]
    fn one_engine_outage_warns_only_when_a_guest_was_expected_running() {
        let mut outage = EngineOutage::default();
        let now = Instant::now();
        let deadline = now + FIRST_CONTACT_GRACE;
        assert_eq!(outage.unavailable(now, false), Some("INFO"));
        assert_eq!(outage.unavailable(deadline, false), None);
        assert_eq!(outage.unavailable(now, true), None);
        assert_eq!(outage.unavailable(deadline, true), Some("WARN"));
        assert_eq!(outage.unavailable(deadline, true), None);
        outage.available(deadline);
        assert_eq!(outage.unavailable(now, true), None);
        let next = deadline + BEAT;
        assert_eq!(outage.unavailable(next, true), Some("INFO"));
        assert_eq!(outage.unavailable(next + FIRST_CONTACT_GRACE, true), Some("WARN"));
    }

    #[test]
    fn live_delivery_updates_preserve_the_proxy_warning_until_it_recovers() {
        let mut state = Observation { connected: true, ..Default::default() };
        let (pending, proxy) = state.row_status(true);
        assert!(proxy.unwrap().contains("Docker proxy"));
        state.delivery.state = DeliveryState::Applied;
        let (applied, warning) = state.row_status(true);
        assert_ne!(applied, pending);
        assert_eq!(warning, proxy);
        assert_eq!(state.row_status(false), (applied, None));
        state.reason = Some(UNKNOWN);
        assert_eq!(state.row_status(true).1, Some(UNKNOWN));
        state.connected = false;
        state.reason = None;
        assert_eq!(state.row_status(true), (None, None));
    }

    #[test]
    fn settings_row_includes_library_progress_and_refusal() {
        let mut d = Delivery::default();
        assert!(d.summary().contains("Library pending"));
        for summary in ["Library applied", "Library failed · Source unavailable"] {
            d.library = Some(summary.into());
            assert!(d.summary().contains(summary));
        }
        d.disconnect();
        assert!(d.summary().contains("Library pending"));
    }

    #[test]
    fn handing_a_link_to_closure_or_quit_invalidates_the_idle_sample() {
        let mut report = Observation {
            connected: true,
            idle_until: Some(Instant::now() + FRESH),
            pulse: Some((Instant::now(), Default::default())),
            ..Default::default()
        };
        report.disconnected();
        assert!(!report.connected && !report.fresh_idle() && report.pulse.is_none());
    }

    #[test]
    fn first_contact_orderly_exit_and_one_recovery_per_container() {
        let mut h = History::default();
        assert!(h.should_start(GuestState::QuitPending).is_err());
        assert!(!h.should_start(GuestState::Live).unwrap());
        assert!(!h.should_start(GuestState::Quit).unwrap());
        assert!(h.should_start(GuestState::Idle).unwrap());
        h.claim(GuestState::Idle).unwrap();
        assert!(h.should_start(GuestState::Idle).unwrap());
        h.live();
        assert!(!h.should_start(GuestState::Idle).unwrap());
        h.claim(GuestState::Lost).unwrap();
        h.refused(GuestState::Lost);
        h.claim(GuestState::Lost).unwrap();
        assert!(h.claim(GuestState::Lost).is_err());
        assert!(h.should_start(GuestState::Idle).is_err());
        h.live();
        assert!(!h.should_start(GuestState::Idle).unwrap());
        assert!(h.should_start(GuestState::Lost).is_err());
        let mut found = History::default();
        found.live();
        assert!(!found.should_start(GuestState::Idle).unwrap());
    }

    /// A container's history goes once no receipt names it. An update's
    /// candidate and the container a rollback returns to are both named.
    #[test]
    fn a_replaced_containers_history_goes_and_a_rollbacks_stays() {
        let mut starts = Histories::default();
        let mut entry = super::super::driver::test_creation_entry("histories");
        let id = entry.record.id.clone();
        let [old, next, stray] = ["a", "b", "c"].map(|c| c.repeat(64));
        for container in [&old, &next, &stray] {
            starts.entry((id.clone(), container.clone())).or_default().live();
        }
        entry.record.container_id = Some(old.clone());
        entry.update = Some(super::super::update::Journal {
            phase: super::super::update::Phase::Probing,
            was_running: true,
            nonce: "d".repeat(32),
            image_id: format!("sha256:{}", "e".repeat(64)),
            digest: format!("sha256:{}", "f".repeat(64)),
            version: 2,
            core_hash: "0".repeat(64),
            candidate: Some(next.clone()),
            control: true,
            seed_version: 0,
            extra: Default::default(),
        });
        let kept = |starts: &Histories| {
            let mut kept: Vec<_> = starts.keys().map(|(_, c)| c.clone()).collect();
            kept.sort();
            kept
        };
        forget_containers(&mut starts, std::slice::from_ref(&entry));
        assert_eq!(kept(&starts), [old, next.clone()]);
        entry.update = None;
        entry.record.container_id = Some(next.clone());
        forget_containers(&mut starts, std::slice::from_ref(&entry));
        assert_eq!(kept(&starts), [next]);
        forget_containers(&mut starts, &[]);
        assert!(starts.is_empty(), "the environment was removed");
    }

    /// The monitor's own look at the registry is what lets a history go.
    #[test]
    fn a_look_at_the_registry_lets_go_of_what_it_no_longer_names() {
        let _alone = crate::agents::stops_for_test();
        let key = (super::super::fresh_id(), "a".repeat(64));
        STARTS.lock().unwrap().entry(key.clone()).or_default().live();
        *FLEET.lock().unwrap() = Some(Fleet::default());
        refresh();
        *FLEET.lock().unwrap() = None;
        assert!(!STARTS.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn busy_writer_vetoes_automatic_shutdown_until_the_latest_attempt_settles() {
        let doc = Snapshot::from_settings(crate::settings::Settings::default(), &mut None).unwrap();
        let mut delivery = Delivery::default();
        delivery.update(Ok(doc.clone()), |_| Ok(Err(Failure::Busy))).unwrap();
        assert!(delivery.before_seal().is_err());
        assert!(!delivery.settled());
        delivery.update(Ok(doc.clone()), |d| Ok(Ok(d.revision().clone()))).unwrap();
        delivery.before_seal().unwrap();
        assert_eq!(delivery.applied, delivery.desired);
        assert!(delivery.settled());
    }

    #[test]
    fn hard_refusals_survive_disconnect_and_back_off_until_an_edit() {
        assert_eq!(Failure::reported("Guest control needs an update."), None);
        assert_eq!(reason_for("Guest control needs an update."), "Guest control needs an update.");
        let mut settings = crate::settings::Settings::default();
        let mut seq = None;
        let doc = Snapshot::from_settings(settings.clone(), &mut seq).unwrap();
        for why in [Failure::Apply, Failure::Invalid, Failure::Stale] {
            let mut report = Observation::default();
            report.delivery.update(Ok(doc.clone()), |_| Ok(Err(why))).unwrap();
            report.disconnected();
            assert_eq!(report.delivery.state, DeliveryState::Failed(why));
            let id = super::super::fresh_id();
            for error in [LOST, "Docker Desktop is unavailable."] {
                report.failed(&id, Instant::now(), &ObserveError::Control(error.into()), false, false);
                assert_eq!(report.reason, Some(error));
                assert_eq!(report.delivery.state, DeliveryState::Failed(why));
            }
            report.delivery.update(Ok(doc.clone()), |_| panic!("sent too soon")).unwrap();
            settings.max_helpers += 1;
            let newer = Snapshot::from_settings(settings.clone(), &mut seq).unwrap();
            report.delivery.update(Ok(newer), |d| Ok(Ok(d.revision().clone()))).unwrap();
            assert_eq!(report.delivery.state, DeliveryState::Applied);
        }
    }

    #[test]
    fn busy_delivery_retries_only_the_latest_revision() {
        let mut status = Delivery::default();
        let mut seq = None;
        let mut settings = crate::settings::Settings::default();
        let first = Snapshot::from_settings(settings.clone(), &mut seq).unwrap();
        let stale = first.0.revision().clone();
        status.update(Ok(first), |_| Ok(Err(Failure::Busy))).unwrap();
        assert_eq!(status.state, DeliveryState::Pending);
        settings.max_helpers += 1;
        let latest = Snapshot::from_settings(settings, &mut seq).unwrap();
        status.update(Ok(latest.clone()), |_| Ok(Ok(stale.clone()))).unwrap();
        assert_eq!(status.state, DeliveryState::Pending);
        status
            .update(Ok(latest.clone()), |s| {
                assert!(s.revision().sequence > stale.sequence);
                Ok(Ok(s.revision().clone()))
            })
            .unwrap();
        assert_eq!(status.state, DeliveryState::Applied);
        status.update(Ok(latest), |_| panic!("duplicate write")).unwrap();
        status.update(Err(Failure::Unreadable), |_| panic!("read failed")).unwrap();
        assert_eq!(status.state, DeliveryState::Failed(Failure::Unreadable));
    }

    #[test]
    fn archived_volumes_do_not_keep_resetting_the_power_countdown() {
        let mut fleet = Fleet::default();
        let mut entry = super::super::driver::test_creation_entry("a");
        assert!(fleet.reconcile(vec![entry.clone()]));
        entry.migration = Some(super::super::store::Migration::Archive);
        assert!(fleet.reconcile(vec![entry.clone()]));
        assert!(!fleet.reconcile(vec![entry]));
        assert!(fleet.targets.is_empty());
        assert!(!fleet.holds());
    }

    #[test]
    fn inactive_observations_clear_holds_until_invalidated_or_stale() {
        let mut fleet = Fleet::default();
        assert!(fleet.holds());
        fleet.reconcile(vec![]);
        assert!(!fleet.holds());
        let id = super::super::fresh_id();
        let mut entry = super::super::driver::test_creation_entry("a");
        entry.record.id = id.clone();
        entry.recovery = true;
        fleet.reconcile(vec![entry]);
        let until = Instant::now() + Duration::from_secs(2);
        while fleet.holds() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        }
        let target = &fleet.targets[&id];
        assert!(target.report().stopped);
        target.report().stopped = false;
        target.report().idle_until = Some(Instant::now() - FRESH);
        assert!(fleet.holds());
        let old = Instant::now();
        target.report().valid_after = Some(Instant::now());
        target.report().set(&id, old, Some(FRESH), None);
        assert!(fleet.holds());
        let mut wait = inactive_delay(&id, Duration::ZERO);
        assert!(wait >= Duration::from_secs(60));
        for _ in 0..5 {
            wait = inactive_delay(&id, wait)
        }
        assert_eq!(wait, Duration::from_secs(300));
    }

    #[test]
    fn uncertain_docker_guest_observations_keep_the_hold() {
        let id = super::super::fresh_id();
        let mut report = Observation::default();
        for reason in ["Docker inspect timed out", "Docker container is paused", "Running guest could not be verified"] {
            report.set(&id, Instant::now(), Some(FRESH), None);
            assert!(report.fresh_idle());
            report.failed(&id, Instant::now(), &ObserveError::Control(reason.into()), false, false);
            assert!(!report.fresh_idle());
        }
    }

    #[test]
    fn launch_or_loss_after_an_idle_heartbeat_vetoes_replacement() {
        for failure in [Some("a launch raced the seal"), None] {
            let id = super::super::fresh_id();
            let (commands, rx) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                let Command::Check(true, reply) = rx.recv().unwrap() else { panic!() };
                if let Some(reason) = failure {
                    reply.send(Err(reason.into())).unwrap()
                }
            });
            let target = Target { worker: Some(Worker { commands, thread }), ..Target::default() };
            target.report().connected = true;
            target.report().set(&id, Instant::now(), Some(FRESH), None);
            let fleet = Fleet { newer: false, checked: Some(Instant::now()), targets: HashMap::from([(id, target)]) };
            assert!(!fleet.holds());
            assert!(decide(fleet.checks().unwrap()).is_err());
        }
    }

    #[test]
    fn a_replacement_hides_only_its_own_control_error_until_its_grace_ends_by_itself() {
        let _alone = crate::agents::stops_for_test();
        let (id, other) = (super::super::fresh_id(), super::super::fresh_id());
        let failing = || {
            let target = Target::default();
            target.report().connected = true;
            target.report().reason = Some(UNKNOWN);
            target
        };
        let fleet = |targets| *FLEET.lock().unwrap() = Some(Fleet { targets, ..Default::default() });
        fleet(HashMap::from([(id.clone(), failing()), (other.clone(), failing())]));
        assert_eq!(row_status(&id).1, Some(UNKNOWN));
        returning(&id);
        assert_eq!(row_status(&id).1, None);
        assert_eq!(row_status(&other).1, Some(UNKNOWN));
        // The update changes the receipt, so the fleet makes a new observation.
        fleet(HashMap::from([(id.clone(), failing()), (other.clone(), failing())]));
        assert_eq!(row_status(&id).1, None);
        // A failed replacement shows its error at once.
        let shown = |id: &EnvironmentId| {
            crate::emit::sent_for_test("environment://delivery")
                .into_iter()
                .filter(|sent| sent["id"] == id.as_str() && sent["error"] == UNKNOWN)
                .count()
        };
        let before = shown(&id);
        returned(&id, false);
        assert_eq!(row_status(&id).1, Some(UNKNOWN));
        assert_eq!(shown(&id), before + 1);
        // After a success it stays hidden, then appears without anyone asking.
        returning(&id);
        settle(&id, Some(Duration::from_millis(150)));
        assert_eq!(row_status(&id).1, None);
        assert!(hushed(&id));
        let until = Instant::now() + Duration::from_secs(10);
        while shown(&id) == before + 1 {
            assert!(Instant::now() < until, "the error never appeared");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(row_status(&id).1, Some(UNKNOWN));
        assert!(!hushed(&id));
        assert_eq!(row_status(&other).1, Some(UNKNOWN));
        *FLEET.lock().unwrap() = None;
    }

    #[test]
    fn expired_wind_down_is_never_sent() {
        let late = || panic!("sent after timeout");
        assert!(dispatch_wind_down(Instant::now(), || panic!("settled after timeout"), late).is_err());
        // Nor where the Library took the rest of the time.
        let settle = || {
            std::thread::sleep(Duration::from_millis(60));
            Ok(())
        };
        assert!(dispatch_wind_down(Instant::now() + Duration::from_millis(50), settle, late).is_err());
    }

    #[test]
    fn slow_inactive_probe_finishes_before_the_live_lease_starts() {
        let (inactive, probe) = mpsc::channel();
        let (live, seal) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let Command::Check(false, reply) = probe.recv().unwrap() else { panic!() };
            assert!(matches!(seal.try_recv(), Err(mpsc::TryRecvError::Empty)));
            reply.send(Ok(None)).unwrap();
            let Command::Check(true, reply) = seal.recv().unwrap() else { panic!() };
            reply.send(Err("busy".into())).unwrap();
        });
        assert!(matches!(decide(Checks {inactive: vec![inactive], live:vec![live]}), Err(e) if e=="busy"));
        worker.join().unwrap();
    }

    #[test]
    fn refused_starts_back_off_even_when_a_settings_writer_is_busy() {
        for why in [Failure::Busy.message(), Failure::Apply.message(), "no reply"] {
            let error = ObserveError::Launch(why.into());
            let mut retry = Backoff::default();
            for seconds in [2, 4, 8, 16, 32, 64, 128, 256, 300, 300] {
                assert_eq!(retry.failure(&error), Duration::from_secs(seconds));
            }
            retry.success(false);
            assert_eq!(retry.failure(&error), RETRY);
        }
    }

    #[test]
    fn repeated_evictions_back_off_until_the_link_is_stable() {
        let error = ObserveError::Control(LOST.into());
        let mut retry = Backoff::default();
        for seconds in [2, 4, 8, 16, 32, 60, 60] {
            retry.success(true);
            assert_eq!(retry.failure(&error), Duration::from_secs(seconds));
        }
        retry.healthy = Some(Instant::now() - FRESH);
        retry.success(true);
        assert_eq!(retry.failure(&error), RETRY);
    }

    #[test]
    fn spawn_failure_and_panic_are_supervised_with_bounded_backoff() {
        let id = super::super::fresh_id();
        let mut target = Target::default();
        target.supervise(&id, || Err(std::io::Error::other("no thread")));
        assert_eq!(target.report().reason, Some(FAILED));
        target.supervise(&id, || panic!("too early"));
        let worker = || {
            let (commands, _) = mpsc::channel();
            Ok(Worker { commands, thread: std::thread::spawn(|| panic!("observer panic")) })
        };
        target.retry = None;
        target.supervise(&id, worker);
        while !target.worker.as_ref().unwrap().thread.is_finished() {
            std::thread::yield_now()
        }
        target.supervise(&id, || panic!("too early"));
        assert!(!target.idle());
        assert_eq!(target.delay, RETRY * 2);
        for _ in 0..10 {
            target.retry = None;
            target.supervise(&id, || Err(std::io::Error::other("no thread")));
        }
        assert_eq!(target.delay, Duration::from_secs(60));
        target.retry = None;
        target.supervise(&id, worker);
        assert!(target.worker.is_some());
    }
}
