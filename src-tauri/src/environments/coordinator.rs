//! The native core owns environment changes. The UI supplies a registry
//! ID and its displayed confirmation, never a Docker command or path.
use super::{
    artifact,
    driver::{
        lifecycle::{self, Action},
        Driver, ENGINE_UNAVAILABLE,
    },
    image,
    store::{Store, Target, BUSY},
    update as maintenance, work, EnvironmentId, EnvironmentName, ImageDescriptor,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, LazyLock, Mutex,
};

pub(crate) const COMMAND: &str = "coordinate_environment";
const CHANGED: &str = "The environment attachment changed.";

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", deny_unknown_fields)]
pub(crate) enum Operation {
    LibraryInbox,
    LibraryPage {
        id: String,
        view: String,
        index: usize,
    },
    LibraryReview {
        id: String,
        view: String,
        accept: bool,
    },
    LibraryPending,
    LibraryBatch,
    LibraryBatchFiles {
        id: String,
        view: String,
        from: usize,
    },
    LibraryAcceptAll {
        token: String,
        ids: Vec<String>,
    },
    List {
        status: bool,
        updates: bool,
        refresh: Option<EnvironmentId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        only: Option<EnvironmentId>,
    },
    Create {
        name: EnvironmentName,
    },
    Attach {
        id: EnvironmentId,
    },
    Prepare {
        id: EnvironmentId,
        generation: u64,
        incarnation: String,
    },
    Cancel {
        id: EnvironmentId,
        generation: u64,
        incarnation: String,
    },
    Lifecycle {
        action: Action,
        request: lifecycle::Request,
    },
    Update {
        request: maintenance::Request,
    },
    Recover {
        request: maintenance::Recover,
    },
    WindDown {
        id: EnvironmentId,
    },
    HeldAnswer {
        answer: super::approvals::Answer,
    },
    HostRead {
        id: EnvironmentId,
        path: String,
        add: bool,
    },
    RevokeNetwork {
        id: EnvironmentId,
        network: String,
    },
    SettingsDelivery {
        id: EnvironmentId,
    },
    Work,
    ReportWork {
        serial: u64,
    },
    CancelCreate {
        serial: u64,
    },
}

impl Operation {
    fn allowed_on(&self, guest: bool, environments: bool) -> bool {
        !guest
            && (environments
                || matches!(
                    self,
                    Self::LibraryInbox
                        | Self::LibraryPage { .. }
                        | Self::LibraryReview { .. }
                        | Self::LibraryPending
                        | Self::LibraryBatch
                        | Self::LibraryBatchFiles { .. }
                        | Self::LibraryAcceptAll { .. }
                ))
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    reservation: Option<Reservation>,
    busy: bool,
}

static TARGETS: LazyLock<Mutex<HashMap<EnvironmentId, State>>> = LazyLock::new(Default::default);
// A stop must exclude both an operation already in flight and one arriving
// between the last check and process exit. Never hold the mutex over I/O.
#[derive(Default)]
struct Activity {
    names: Vec<String>,
    count: usize,
    closing: bool,
}

static SETTLED: std::sync::Condvar = std::sync::Condvar::new();
static WORK: Mutex<Activity> = Mutex::new(Activity { count: 0, closing: false, names: Vec::new() });

pub(crate) struct Ticket<'a> {
    gate: &'a Mutex<Activity>,
    closing: bool,
    name: Option<String>,
}

impl Ticket<'_> {
    pub(super) fn named(mut self, name: &str) -> Self {
        self.gate.lock().unwrap_or_else(|e| e.into_inner()).names.push(name.to_owned());
        self.name = Some(name.to_owned());
        self
    }

    fn target(self, id: &EnvironmentId) -> Self {
        match registered(id) {
            Ok(row) => self.named(row.name.as_str()),
            Err(_) => self.named(id.as_str()),
        }
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut state = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if self.closing {
            state.closing = false;
        } else {
            if let Some(name) = &self.name {
                if let Some(i) = state.names.iter().position(|n| n == name) {
                    state.names.swap_remove(i);
                }
            }
            state.count -= 1;
            SETTLED.notify_all();
        }
    }
}

fn admit(gate: &Mutex<Activity>, closing: bool) -> Result<Ticket<'_>, String> {
    let mut state = gate.lock().unwrap_or_else(|e| e.into_inner());
    if state.closing {
        return Err("The core is stopping.".into());
    }
    if closing {
        if state.count != 0 {
            return Err("A Docker environment operation is still in progress.".into());
        }
        state.closing = true;
    } else {
        state.count += 1;
    }
    Ok(Ticket { gate, closing, name: None })
}

pub(crate) fn starting() -> Result<Ticket<'static>, String> {
    admit(&WORK, false)
}

#[cfg(not(test))]
pub(crate) fn retire_sidecars() {
    if crate::core_volume::root().is_none() {
        super::monitor::shutdown();
    }
}

pub(crate) fn watch() {
    super::monitor::watch();
}

fn pending() -> bool {
    TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .any(|state| state.reservation.as_ref().is_some_and(|reservation| reservation.pending.is_some()))
}

pub(super) fn frozen() -> bool {
    WORK.lock().unwrap_or_else(|e| e.into_inner()).closing
}

pub(super) fn freeze_membership() -> Result<Ticket<'static>, String> {
    let held = admit(&WORK, true)?;
    if pending() {
        return Err("A Docker environment start is pending.".into());
    }
    Ok(held)
}

pub(crate) fn operations() -> bool {
    WORK.lock().unwrap_or_else(|e| e.into_inner()).count != 0 || pending()
}

pub(crate) fn busy() -> bool {
    operations() || crate::power::armed_or_closing() || super::monitor::held()
}

pub(crate) struct Shutdown {
    _work: Ticket<'static>,
    _guests: Vec<super::control::Sealed>,
}

/// A short start in flight must not turn a tray Quit into a window
/// restart. Close admission before waiting. A long-running replacement
/// keeps its core, as killing its owner would strand the transaction.
pub(crate) fn quit() -> Result<Shutdown, String> {
    let work = freeze_for_quit(&WORK, &SETTLED, std::time::Duration::from_secs(8))?;
    Ok(Shutdown { _work: work, _guests: Vec::new() })
}

fn freeze_for_quit<'a>(gate: &'a Mutex<Activity>, settled: &std::sync::Condvar, wait: std::time::Duration) -> Result<Ticket<'a>, String> {
    let mut state = gate.lock().unwrap_or_else(|e| e.into_inner());
    if state.closing {
        return Err("The core is stopping.".into());
    }
    state.closing = true;
    let (mut state, _) = settled.wait_timeout_while(state, wait, |s| s.count != 0).unwrap_or_else(|e| e.into_inner());
    if state.count != 0 {
        state.closing = false;
        let mut names = state.names.clone();
        names.sort();
        names.dedup();
        let pending = if names.is_empty() { "a Docker operation".into() } else { names.join(", ") };
        return Err(format!("Quit is waiting for {pending}. Let the operation finish and try Quit again."));
    }
    Ok(Ticket { gate, closing: true, name: None })
}

pub(crate) fn seal(quit: bool) -> Result<Shutdown, String> {
    shutdown(quit, super::monitor::confirm)
}

fn shutdown(quit: bool, confirm: impl FnOnce() -> Result<Vec<super::control::Sealed>, String>) -> Result<Shutdown, String> {
    let work = admit(&WORK, true)?;
    // The arm takes a work ticket too. Once sealed, no new rule can
    // slip between this check and the last guest decision.
    if !quit && crate::power::armed_or_closing() {
        return Err("A power rule is armed or closing.".into());
    }
    let guests = if quit {
        Vec::new()
    } else {
        if pending() {
            return Err("A Docker environment start is pending.".into());
        }
        confirm()?
    };
    Ok(Shutdown { _work: work, _guests: guests })
}

// One connection owns each start reservation. A detached generation can
// neither start a guest nor revoke a later attachment to the same target.
#[derive(Clone, Default)]
pub(crate) struct Connection {
    window: u64,
    closed: Arc<AtomicBool>,
}

struct Reservation {
    owner: Connection,
    pending: Option<String>,
}

impl State {
    fn owned_by(&self, owner: &Connection) -> bool {
        self.reservation.as_ref().is_some_and(|r| Arc::ptr_eq(&r.owner.closed, &owner.closed))
    }
}

impl Connection {
    pub(crate) fn on_window(mut self, id: u64) -> Self {
        self.window = id;
        self
    }
    pub(crate) fn admitted(hello: &crate::ipc::Hello, window: bool) -> Option<Self> {
        (window
            && hello.role == "ui"
            && hello.version.as_deref() == Some(env!("CARGO_PKG_VERSION"))
            && hello.fingerprint.as_deref() == Some(env!("LUNA_CORE_FP")))
        .then(Self::default)
    }

    pub(crate) fn disconnect(&self) {
        let mut targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        self.closed.store(true, Ordering::Release);
        for state in targets.values_mut().filter(|s| s.owned_by(self)) {
            state.reservation = None;
        }
    }

    pub(super) fn reserve(&self, id: &EnvironmentId, container: String) -> Result<u64, String> {
        let mut targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err(CHANGED.into());
        }
        let state = targets.entry(id.clone()).or_default();
        if state.busy {
            return Err("The environment is under maintenance.".into());
        }
        state.generation += 1;
        state.reservation = Some(Reservation { owner: self.clone(), pending: Some(container) });
        Ok(state.generation)
    }

    pub(super) fn cancel(&self, id: &EnvironmentId, generation: u64) {
        let mut targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = targets.get_mut(id).filter(|s| s.generation == generation && s.owned_by(self)) {
            state.reservation = None;
        }
    }

    pub(super) fn prepare(
        &self,
        id: &EnvironmentId,
        generation: u64,
        driver: impl FnOnce() -> Result<Driver, String>,
    ) -> Result<crate::ipc::Welcome, String> {
        // Consume before any fallible setup, including the work and target
        // locks. Only the first Prepare can claim this generation.
        let work = admit(&WORK, false);
        let container = TARGETS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(id)
            .filter(|s| s.generation == generation && s.owned_by(self))
            .and_then(|s| s.reservation.as_mut()?.pending.take())
            .ok_or(CHANGED)?;
        let result = (|| {
            let _work = work?.target(id);
            super::monitor::invalidate(id);
            let result = driver().and_then(|driver| {
                driver.prepare(id, &container, || {
                    // Serialize detach with the actual spawn, never the Docker
                    // inspections before it or the handshake after it.
                    let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
                    if !targets.get(id).is_some_and(|s| s.generation == generation && s.owned_by(self)) {
                        return Err(CHANGED.into());
                    }
                    Ok(targets)
                })
            });
            super::monitor::invalidate(id);
            result
        })();
        self.cancel(id, generation);
        result
    }

    pub(crate) fn dispatch(&self, args: Value) -> Result<Value, String> {
        let op: Operation = serde_json::from_value(args).map_err(|_| "bad arguments for Docker environments")?;
        if !op.allowed_on(crate::core_volume::root().is_some(), image::environments_enabled()) {
            return Err("Docker environments require a This PC window connection.".into());
        }
        self.run(op)
    }

    /// Nobody waits for the answer any more: the window left, or Luna quits.
    fn gone(&self) -> bool {
        self.closed.load(Ordering::Acquire) || frozen()
    }

    fn run(&self, op: Operation) -> Result<Value, String> {
        match op {
            Operation::LibraryPage { id, view, index } => crate::library::exchange::page(&id, &view, index),
            Operation::LibraryInbox => crate::library::exchange::incoming(true),
            Operation::LibraryReview { id, view, accept } => crate::library::exchange::review(&id, &view, accept),
            Operation::LibraryPending => crate::library::exchange::pending(),
            Operation::LibraryBatch => crate::library::exchange::batch_plan(),
            Operation::LibraryBatchFiles { id, view, from } => crate::library::exchange::batch_files(&id, &view, from),
            Operation::LibraryAcceptAll { token, ids } => crate::library::exchange::accept_all(&token, &ids),
            Operation::List { status: true, updates: false, refresh: None, only: Some(id) } => {
                STATUS_READS.read(&id, || list(true, false, None, Some(&id)))
            }
            Operation::List { status: true, updates: true, .. } | Operation::List { status: true, refresh: Some(_), .. } => {
                Err("Check environment status and image offers separately.".into())
            }
            Operation::List { status, updates, refresh, only } => list(status, updates, refresh.as_ref(), only.as_ref()),
            Operation::HeldAnswer { answer } => {
                if self.closed.load(Ordering::Acquire) {
                    return Err(CHANGED.into());
                }
                super::approvals::answer(self.window, answer)?;
                Ok(Value::Null)
            }
            Operation::HostRead { id, path, add } => {
                if self.closed.load(Ordering::Acquire) {
                    return Err(CHANGED.into());
                }
                #[cfg(windows)]
                {
                    super::host_read::edit(&id, path, add)?;
                    list(false, false, None, None)
                }
                #[cfg(not(windows))]
                {
                    let _ = (id, path, add);
                    Err("Host-read folders require Windows.".into())
                }
            }
            Operation::RevokeNetwork { id, network } => {
                if self.closed.load(Ordering::Acquire) {
                    return Err(CHANGED.into());
                }
                super::net_join::revoke(&id, &network)?;
                list(false, false, None, None)
            }
            Operation::SettingsDelivery { id } => {
                registered(&id)?;
                serde_json::to_value(super::monitor::delivery(&id)).map_err(|e| e.to_string())
            }
            Operation::WindDown { id } => {
                let _work = admit(&WORK, false)?.target(&id);
                super::monitor::wind_down(&id)?;
                Ok(Value::Null)
            }
            Operation::Work => Ok(work::snapshot()),
            Operation::ReportWork { serial } => {
                work::report(serial);
                Ok(Value::Null)
            }
            Operation::CancelCreate { serial } => Ok(json!({"accepted": work::cancel_create(serial)})),
            Operation::Attach { id } => {
                let _work = admit(&WORK, false)?.target(&id);
                #[cfg(not(luna_test))]
                Driver::supported_engine()?;
                let container = Driver::attachable(&id)?.container_id.ok_or("Environment creation is incomplete.")?;
                let generation = self.reserve(&id, container.clone())?;
                Ok(json!({"generation":generation,"container":container,"incarnation":crate::ipc::incarnation()}))
            }
            Operation::Prepare { id, generation, incarnation } => {
                if incarnation != crate::ipc::incarnation() {
                    return Err(CHANGED.into());
                }
                let welcome = self.prepare(&id, generation, Driver::new)?;
                serde_json::to_value(welcome).map_err(|e| e.to_string())
            }
            Operation::Cancel { id, generation, incarnation } => {
                if incarnation == crate::ipc::incarnation() {
                    self.cancel(&id, generation);
                }
                Ok(Value::Null)
            }
            Operation::Create { name } => {
                let _work = admit(&WORK, false)?.named(name.as_str());
                let result = work::Operation::run(None, name.clone(), maintenance::Progress::CheckingImage, |work| create(name, work));
                super::monitor::refresh();
                result
            }
            Operation::Lifecycle { action, request } => {
                let notice = change(&crate::paths::data_dir(), &request.id, action, |target| {
                    // A queued request cannot begin after its window has
                    // disconnected. Once begun, List sees the busy target.
                    if self.closed.load(Ordering::Acquire) {
                        return Err(CHANGED.into());
                    }
                    let result = lifecycle::run(target, action, &request, &|_| {});
                    if result.is_ok() && matches!(action, Action::Start | Action::Stop) {
                        super::monitor::expect_running(&request.id, action == Action::Start);
                    }
                    result
                })?;
                Ok(json!({"cleanupNotice":notice}))
            }
            Operation::Update { request } => {
                let kind = Kind::Replacement { wait: BUSY_WAIT, abandoned: &|| self.gone() };
                let phase = if request.offered_digest == request.expected_digest {
                    maintenance::Progress::Refreshing
                } else {
                    maintenance::Progress::Updating
                };
                work::Operation::run(Some(request.id.clone()), registered(&request.id)?.name, phase, |work| {
                    maintain(&crate::paths::data_dir(), &request.id, kind, |target| {
                        Driver::new()?.update(target, &request, |phase| work.phase(phase))
                    })
                })
            }
            Operation::Recover { request } => {
                let kind = Kind::Replacement { wait: BUSY_WAIT, abandoned: &|| self.gone() };
                work::Operation::run(Some(request.id.clone()), registered(&request.id)?.name, maintenance::Progress::Restoring, |work| {
                    maintain(&crate::paths::data_dir(), &request.id, kind, |target| {
                        Driver::new()?.recover_update(target, &request, |phase| work.phase(phase))
                    })
                })
            }
        }
    }
}

pub(crate) fn record_lifecycle<T>(
    root: &std::path::Path,
    id: &EnvironmentId,
    action: Action,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let removal = action == Action::Remove;
    let save = |failure| {
        if let Err(why) = Store::note_lifecycle(root, id, removal, failure) {
            crate::log::warn("environment", &format!("Could not save the lifecycle outcome: {why}"));
        }
    };
    if removal {
        save(None);
    }
    let result = run().map_err(super::said::in_words);
    if matches!(action, Action::Stop | Action::Remove) {
        // One refused as work runs changed nothing, and holds no longer than
        // that work: the window that asked says it for as long.
        save(result.as_ref().err().map(String::as_str).filter(|why| !luna_window::held_by_work(why)));
    }
    result
}

fn registered(id: &EnvironmentId) -> Result<super::EnvironmentRecord, String> {
    Driver::registered()?.into_iter().find(|r| r.id == *id).ok_or_else(|| "This Docker environment is not registered on This PC".into())
}

/// How long a user's Update, Refresh or Recover waits for a target another
/// operation holds, before it is refused as busy.
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
const BUSY_POLL: std::time::Duration = std::time::Duration::from_millis(100);

enum Kind<'a> {
    /// Stop, Forget: a busy target refuses at once.
    Immediate,
    /// Remove: as those, and also while its Library is on its way there. The
    /// removal saves the edits made in it, which a delivery cut in two would
    /// not let it do.
    Removal,
    /// Refused at once as well, but the guest's core needs a moment to
    /// answer, so failed contact is expected as after a replacement.
    Start,
    /// The container is replaced, so the guest link breaks as expected
    /// (monitor.rs `returning`). A busy target is waited for, until the
    /// request is abandoned or the wait ends.
    Replacement { wait: std::time::Duration, abandoned: &'a dyn Fn() -> bool },
}

impl Kind<'_> {
    fn of(action: Action) -> Self {
        match action {
            Action::Start => Self::Start,
            Action::Remove => Self::Removal,
            Action::Stop | Action::Forget => Self::Immediate,
        }
    }
}

/// Retries the whole open, so no target lock is held between tries. Once
/// abandoned during the wait, nothing is replaced.
fn open_target(root: &std::path::Path, id: &EnvironmentId, kind: &Kind) -> Result<Target, String> {
    let Kind::Replacement { wait, abandoned } = kind else { return Target::open(root, id) };
    let deadline = std::time::Instant::now() + *wait;
    let mut waited = false;
    loop {
        match Target::open(root, id) {
            Err(why) if why == BUSY && std::time::Instant::now() < deadline && !abandoned() => {
                waited = true;
                std::thread::sleep(BUSY_POLL.min(deadline.saturating_duration_since(std::time::Instant::now())));
            }
            Ok(_) if waited && abandoned() => return Err(CHANGED.into()),
            result => return result,
        }
    }
}

fn maintain<T>(root: &std::path::Path, id: &EnvironmentId, kind: Kind, run: impl FnOnce(Target) -> Result<T, String>) -> Result<T, String> {
    let replaced = matches!(kind, Kind::Replacement { .. });
    let done = maintain_alone(root, id, kind, run)?;
    if replaced {
        #[cfg(test)]
        tests::CLEANING.with_borrow(|clean| clean.iter().for_each(|clean| clean()));
        // Its answers can take minutes, and the environment is usable now.
        #[cfg(not(test))]
        std::thread::spawn(clean_images);
    }
    Ok(done)
}

/// Removes the images updates have replaced: after each, and every few hours
/// (pty/probe.rs) for one that was still needed then or whose core ended first.
pub(crate) fn clean_images() {
    let root = crate::paths::data_dir();
    // Most often there is none, and Docker is not asked.
    if Store::leftovers(&root).is_ok_and(|(images, _)| images.is_empty()) {
        return;
    }
    if let Err(why) = Driver::new().and_then(|driver| driver.clean_images()) {
        crate::log::info("environments", &format!("Cannot look at the previous environment images: {why}"));
    }
}

fn maintain_alone<T>(
    root: &std::path::Path,
    id: &EnvironmentId,
    kind: Kind,
    run: impl FnOnce(Target) -> Result<T, String>,
) -> Result<T, String> {
    let _work = admit(&WORK, false)?.target(id);
    // A competing operation can refuse this lock. Leave the current
    // attachment intact unless maintenance actually owns the target.
    // The request is checked against the record the wait ended with.
    let target = open_target(root, id, &kind)?;
    let _gate = Store::relay_gate(root, id, false)?;
    let mut targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let state = targets.entry(id.clone()).or_default();
    if state.busy {
        return Err("The environment is already under maintenance.".into());
    }
    state.reservation = None;
    state.busy = true;
    state.generation += 1;
    drop(targets);
    struct Clear<'a> {
        id: &'a EnvironmentId,
        returning: bool,
        succeeded: std::cell::Cell<bool>,
    }
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            super::monitor::invalidate(self.id);
            if let Some(state) = TARGETS.lock().unwrap_or_else(|e| e.into_inner()).get_mut(self.id) {
                state.busy = false;
            }
            // A failure also ends the quiet an earlier operation left.
            if self.returning || !self.succeeded.get() {
                super::monitor::returned(self.id, self.succeeded.get());
            }
        }
    }
    let clear = Clear { id, returning: !matches!(kind, Kind::Immediate | Kind::Removal), succeeded: false.into() };
    if clear.returning {
        super::monitor::returning(id);
    }
    super::monitor::begin_maintenance(id);
    let removal = matches!(kind, Kind::Removal);
    let settled = super::monitor::settle_for_maintenance(id, !removal);
    if removal && !settled {
        return Err(super::update::LIBRARY.into());
    }
    // The others go on to the seal, which the guest gives once it is through.
    let result = run(target).map_err(|why| if settled { why } else { super::said::over_the_library(&why) });
    clear.succeeded.set(result.is_ok());
    result
}

/// A lifecycle action on its target. Of one removed or forgotten nothing is
/// kept, the making that failed under its name included; the name is the
/// target's own, as one whose removal broke off is not among the registered.
fn change<T>(
    root: &std::path::Path,
    id: &EnvironmentId,
    action: Action,
    run: impl FnOnce(Target) -> Result<T, String>,
) -> Result<T, String> {
    let mut name = None;
    let done = maintain(root, id, Kind::of(action), |target| {
        name = Some(target.entry.record.name.clone());
        run(target)
    })?;
    if matches!(action, Action::Remove | Action::Forget) {
        TARGETS.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        work::forget(id, name.as_ref());
        STARTUP.lock().unwrap_or_else(|e| e.into_inner()).restarting.remove(id);
    }
    Ok(done)
}

fn pending_maintenance() -> Vec<EnvironmentId> {
    TARGETS.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(_, s)| s.busy).map(|(id, _)| id.clone()).collect()
}

pub(super) fn target_busy(id: &EnvironmentId) -> bool {
    TARGETS.lock().unwrap_or_else(|e| e.into_inner()).get(id).is_some_and(|state| state.busy)
}

type StatusResult = Result<Value, String>;
type StatusWaiters = Vec<std::sync::mpsc::Sender<StatusResult>>;

#[derive(Default)]
struct StatusReads {
    active: Mutex<HashMap<EnvironmentId, StatusWaiters>>,
    slow: Mutex<HashMap<EnvironmentId, std::time::Instant>>,
}

// Each read revalidates the Docker engine and resource receipts. The
// usual duration can span most of the window's ten-second polling tick.
const SLOW_STATUS: std::time::Duration = std::time::Duration::from_secs(12);

// The core owns each read through completion, including after a window
// stops waiting for its reply. The control observer uses its own lane.
static STATUS_READS: LazyLock<StatusReads> = LazyLock::new(Default::default);

impl StatusReads {
    fn read(&self, id: &EnvironmentId, inspect: impl FnOnce() -> StatusResult) -> StatusResult {
        let joined = {
            let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
            match active.entry(id.clone()) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let (send, receive) = std::sync::mpsc::channel();
                    entry.get_mut().push(send);
                    Some(receive)
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(Vec::new());
                    None
                }
            }
        };
        if let Some(joined) = joined {
            return joined.recv().map_err(|_| "The environment status check closed.")?;
        }
        let started = std::time::Instant::now();
        let result = inspect();
        let now = std::time::Instant::now();
        let elapsed = now.duration_since(started);
        if self.report_slow(id, now, elapsed) {
            crate::diagnostics::record("background-command", "environment-status", elapsed.as_millis() as u64);
        }
        let waiters = self.active.lock().unwrap_or_else(|e| e.into_inner()).remove(id).unwrap_or_default();
        for waiter in waiters {
            let _ = waiter.send(result.clone());
        }
        result
    }

    fn report_slow(&self, id: &EnvironmentId, now: std::time::Instant, elapsed: std::time::Duration) -> bool {
        let mut slow = self.slow.lock().unwrap_or_else(|e| e.into_inner());
        // A removed or no longer polled environment eventually drops out.
        slow.retain(|_, last| now.saturating_duration_since(*last) < std::time::Duration::from_secs(120));
        if elapsed < SLOW_STATUS {
            slow.remove(id);
            return false;
        }
        slow.insert(id.clone(), now).is_none()
    }
}

#[test]
fn slow_environment_status_reports_once_until_it_recovers() {
    use std::time::{Duration, Instant};
    let reads = StatusReads::default();
    let id = EnvironmentId::try_from("5".repeat(32)).unwrap();
    let other = EnvironmentId::try_from("6".repeat(32)).unwrap();
    let now = Instant::now();
    let normal = Duration::from_secs(10);
    assert!(!reads.report_slow(&id, now, normal));
    assert!(reads.report_slow(&id, now, SLOW_STATUS));
    assert!(!reads.report_slow(&id, now, SLOW_STATUS));
    assert!(reads.report_slow(&other, now, SLOW_STATUS));
    assert!(!reads.report_slow(&id, now, normal));
    assert!(reads.report_slow(&id, now, SLOW_STATUS));
}

#[test]
fn overlapping_status_calls_share_the_in_flight_answer() {
    let active = StatusReads::default();
    let id = EnvironmentId::try_from("5".repeat(32)).unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    let (entered, running) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            active.read(&id, move || {
                entered.send(()).unwrap();
                wait.recv_timeout(std::time::Duration::from_secs(4)).map_err(|why| why.to_string())?;
                Ok(json!("Running"))
            })
        });
        running.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
        let second = scope.spawn(|| active.read(&id, || Err("Duplicate inspection".into())));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while active.active.lock().unwrap()[&id].is_empty() {
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap().unwrap(), "Running");
        assert_eq!(second.join().unwrap().unwrap(), "Running");
    });
}

const DOCKER_STARTUP_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
struct StartupGrace {
    engine_unavailable: Option<std::time::Instant>,
    restarting: HashMap<EnvironmentId, GuestStartup>,
}

static STARTUP: LazyLock<Mutex<StartupGrace>> = LazyLock::new(Default::default);

struct GuestStartup {
    first_restart: std::time::Instant,
    running_since: Option<std::time::Instant>,
}

impl StartupGrace {
    fn engine_status(&mut self, now: std::time::Instant, probe_error: Option<&str>, row_error: Option<&str>) -> Option<String> {
        let Some(error) = probe_error.or(row_error) else {
            self.engine_unavailable = None;
            return None;
        };
        Some(if now.duration_since(*self.engine_unavailable.get_or_insert(now)) < DOCKER_STARTUP_GRACE {
            "Waiting for Docker Desktop…".into()
        } else if error.starts_with(ENGINE_UNAVAILABLE) {
            // What follows is the output of Docker's CLI.
            "Docker Desktop is unavailable. Start it and retry.".into()
        } else {
            format!("Docker Desktop is unavailable. Start it and retry. {error}")
        })
    }

    fn show_row(&mut self, now: std::time::Instant, id: &EnvironmentId, row: &mut Value, engine_problem: Option<&str>) {
        match row["status"].as_str() {
            Some("Engine unavailable") => match engine_problem {
                Some("Waiting for Docker Desktop…") => row["status"] = "Waiting for Docker Desktop".into(),
                Some(problem) => row["statusDetail"] = problem.into(),
                None if row["statusDetail"].is_null() => row["statusDetail"] = "Check Docker Desktop and retry.".into(),
                None => {}
            },
            Some("Restarting") => {
                let guest = self.restarting.entry(id.clone()).or_insert(GuestStartup { first_restart: now, running_since: None });
                guest.running_since = None;
                if now.duration_since(guest.first_restart) < DOCKER_STARTUP_GRACE {
                    row["status"] = "Guest starting".into();
                } else {
                    row["statusDetail"] = "The container keeps restarting. Check Docker Desktop and retry.".into();
                }
            }
            Some("Running") => {
                // A crash loop can briefly be running between restarts.
                if self
                    .restarting
                    .get_mut(id)
                    .is_some_and(|guest| now.duration_since(*guest.running_since.get_or_insert(now)) >= DOCKER_STARTUP_GRACE)
                {
                    self.restarting.remove(id);
                }
            }
            Some("Checking" | "Inspection in progress") | None => {}
            _ => {
                self.restarting.remove(id);
            }
        }
    }
}

#[test]
fn docker_startup_grace_ends_with_the_probe_error_or_restart_guidance() {
    let mut grace = StartupGrace::default();
    let id = EnvironmentId::try_from("5".repeat(32)).unwrap();
    let now = std::time::Instant::now();
    let end = now + DOCKER_STARTUP_GRACE;
    let engine_error = "fixture Docker CLI is unavailable";
    let pending = grace.engine_status(now, Some(engine_error), None);
    let mut engine = json!({"status":"Engine unavailable"});
    grace.show_row(now, &id, &mut engine, pending.as_deref());
    assert_eq!(engine["status"], "Waiting for Docker Desktop");
    // The global probe can succeed just before the row loses the engine.
    let failed = grace.engine_status(end, None, Some("fixture row probe failed"));
    let mut engine = json!({"status":"Engine unavailable"});
    grace.show_row(end, &id, &mut engine, failed.as_deref());
    assert_eq!(engine["status"], "Engine unavailable");
    assert!(engine["statusDetail"].as_str().unwrap().contains("fixture row probe failed"));
    let silent = grace.engine_status(end, Some(&format!("{ENGINE_UNAVAILABLE} docker info failed: no such pipe")), None);
    assert_eq!(silent.as_deref(), Some("Docker Desktop is unavailable. Start it and retry."));
    assert_eq!(grace.engine_status(end, None, None), None);
    assert_eq!(grace.engine_status(end, None, Some(engine_error)), pending);
    grace.show_row(end, &id, &mut engine, pending.as_deref());
    assert_eq!(engine["status"], "Waiting for Docker Desktop");

    let mut guest = json!({"status":"Restarting"});
    grace.show_row(now, &id, &mut guest, None);
    assert_eq!(guest["status"], "Guest starting");
    for when in [end, end + DOCKER_STARTUP_GRACE] {
        grace.show_row(when, &id, &mut json!({"status":"Running"}), None);
        let mut guest = json!({"status":"Restarting"});
        grace.show_row(when, &id, &mut guest, None);
        assert_eq!(guest["status"], "Restarting");
        assert!(guest["statusDetail"].as_str().unwrap().contains("keeps restarting"));
    }
    let mut stopped = json!({"status":"Stopped"});
    grace.show_row(end, &id, &mut stopped, None);
    assert_eq!(stopped["status"], "Stopped");
    assert!(!grace.restarting.contains_key(&id));
}

#[test]
fn an_image_floor_conflict_is_a_busy_offer_instead_of_a_failed_check() {
    let busy = list_with_offer(None, true, Ok(Vec::new()), Err(BUSY));
    assert_eq!(busy["updateBusy"], true);
    assert!(busy["updateError"].is_null());
    let failed = list_with_offer(None, true, Ok(Vec::new()), Err("fixture channel failure"));
    assert_eq!(failed["updateBusy"], false);
    assert_eq!(failed["updateError"], "fixture channel failure");
}

fn list(checking: bool, updates: bool, refresh: Option<&EnvironmentId>, only: Option<&EnvironmentId>) -> Result<Value, String> {
    // A snapshot, an engine check and the image channel have separate
    // deadlines. The window publishes each local result before asking for the offer.
    let admission =
        |id: &EnvironmentId| TARGETS.lock().unwrap_or_else(|e| e.into_inner()).get(id).map(|state| (state.generation, state.busy));
    let sampled = only.filter(|_| checking).map(|id| (id, admission(id)));
    let root = crate::paths::data_dir();
    let before = sampled.and_then(|_| Store::lifecycle_failures(&root).ok());
    let probe = checking.then(Driver::probe);
    // Sample before the registry. A removal may finish between reading
    // the row and replying to the reconnected window.
    let mut pending = pending_maintenance();
    let mut rows = Driver::update_rows(probe.as_ref().and_then(|result| result.as_ref().ok()), checking, only);
    let offer = (updates && rows.as_ref().is_ok_and(|rows| rows.iter().any(|row| row.supported && row.provisioning.is_none())))
        .then(image::update_offer);
    if offer.is_some() && rows.as_ref().is_ok_and(|rows| rows.iter().any(|row| row.provisioning.is_some())) {
        // An accepted offer may have raised the floor for an interrupted creation.
        rows = Driver::update_rows(None, false, only);
    }
    if let (Some((id, admitted)), Ok(rows)) = (sampled, &mut rows) {
        if let Some(row) = rows.first_mut() {
            let current = Store::snapshot(&root).ok().and_then(|entries| entries.into_iter().find(|entry| &entry.record.id == id));
            if admitted != admission(id)
                || admitted.is_some_and(|(_, busy)| busy)
                || !current.is_some_and(|entry| lifecycle::fingerprint(&entry) == row.fingerprint)
            {
                row.status = "Inspection in progress";
                row.removable = false;
                row.forget_resources = None;
            } else if row.status == "Stopped" {
                if let Some(message) = before.as_ref().and_then(|all| all.get(id.as_str())).and_then(|row| row.stop.as_deref()) {
                    let _ = Store::clear_stopped_failure(&root, id, message);
                }
            }
        }
    }
    let row_error = rows.as_ref().ok().and_then(|rows| rows.iter().find_map(|row| row.probe_error.clone()));
    let available = (probe.as_ref().is_some_and(Result::is_ok) && row_error.is_none()) || (!checking && cfg!(luna_test));
    let mut result = list_with_offer(refresh, available, rows, offer.as_ref().map(Result::as_ref).transpose().map_err(String::as_str));
    let now = std::time::Instant::now();
    let mut startup = STARTUP.lock().unwrap_or_else(|e| e.into_inner());
    let engine_problem =
        probe.as_ref().and_then(|result| startup.engine_status(now, result.as_ref().err().map(String::as_str), row_error.as_deref()));
    if let Some(rows) = result["environments"].as_array_mut() {
        let grants = Store::grants(&root)?;
        for row in rows {
            let id: EnvironmentId = serde_json::from_value(row["id"].clone()).expect("registry row ID");
            let name: EnvironmentName = serde_json::from_value(row["name"].clone()).expect("registry row name");
            if pending.contains(&id) || work::active(&id, &name) {
                if !pending.contains(&id) {
                    pending.push(id.clone());
                }
                quiet_row(row);
            } else if let Some(grace) = super::monitor::settling_for(&id) {
                row["settlingMs"] = json!(grace.as_millis());
            }
            if checking {
                startup.show_row(now, &id, row, engine_problem.as_deref());
            }
            let grant = row["id"].as_str().and_then(|id| grants.get(id));
            #[cfg(windows)]
            {
                let folders = grant.map(|grant| &grant.host_read);
                row["hostRead"] = json!(folders.map(Vec::as_slice).unwrap_or_default());
            }
            let networks = grant
                .into_iter()
                .flat_map(|grant| &grant.network_joins)
                .map(|network| json!({"id":network.id,"name":network.name}))
                .collect::<Vec<_>>();
            row["networkJoins"] = json!(networks);
        }
    }
    drop(startup);
    result["statusError"] = json!(engine_problem);
    if let (Ok(failures), Some(rows)) = (Store::lifecycle_failures(&root), result["environments"].as_array_mut()) {
        for row in rows {
            let failure = row["id"].as_str().and_then(|id| failures.get(id)).filter(|_| row["status"] != "Inspection in progress");
            if let Some(failure) = failure {
                row["lifecycleFailure"] = json!(match (&failure.stop, &failure.remove) {
                    (Some(stop), Some(remove)) => Some(format!("Stop failed. {stop}\nRemoval failed. {remove}")),
                    (stop, remove) => stop.clone().or_else(|| remove.clone()),
                });
            }
        }
    }
    result["pendingMaintenance"] = json!(pending);
    Ok(result)
}

fn quiet_row(row: &mut Value) {
    row["status"] = "Inspection in progress".into();
    row["statusRetry"] = true.into();
    row["removable"] = false.into();
    row["removing"] = false.into();
    row["recreate"] = false.into();
    for field in ["recovery", "provisioning", "controlError", "settingsDelivery", "forgetResources", "offeredDigest"] {
        row[field] = Value::Null;
    }
}

fn list_with_offer(
    id: Option<&EnvironmentId>,
    available: bool,
    rows: Result<Vec<maintenance::Row>, String>,
    offer: Result<Option<&ImageDescriptor>, &str>,
) -> Value {
    let targets = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "available": available, "canCreate": available && rows.is_ok(),
        "registryError": rows.as_ref().err(),
        "updateBusy": matches!(offer, Err(BUSY)),
        "updateError": offer.err().filter(|error| *error != BUSY),
        "environments": rows.unwrap_or_default().iter().map(|row| {
            let rec = &row.record;
            // Nobody hears a mismatch from a stopped one, and an old receipt
            // cannot start to give it. Its core is offered all the same.
            let refresh = row.needs_core_refresh || id == Some(&rec.id);
            let offered = offered_update(row, offer.ok().flatten(), refresh);
            let (delivery, control_error) = super::monitor::row_status(&rec.id);
            json!({
                "id":rec.id,"name":rec.name.as_str(),"generation":targets.get(&rec.id).map_or(0, |state| state.generation),"containerId":rec.container_id,"digest":rec.image_digest,"offeredDigest":offered,
                "settingsDelivery":delivery,
                "controlError":control_error,"status":row.status,"statusDetail":row.probe_error.as_ref().map(|why| format!("Check Docker Desktop and retry. {why}")),
                "fingerprint":row.fingerprint,"volume":rec.volume,"removing":row.removing,"removable":row.removable,
                "statusRetry":lifecycle::retry_status(row.status, row.forget_resources.is_some()),
                "forgetResources":row.forget_resources,
                "recovery":row.recovery,"recreate":!row.supported,"provisioning":row.provisioning,
            })
        }).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
pub(crate) fn fixture_environment_rows() -> Value {
    list_with_offer(None, true, Ok(Vec::new()), Ok(None))
}

fn offered_update<'a>(row: &maintenance::Row, offer: Option<&'a ImageDescriptor>, refresh: bool) -> Option<&'a str> {
    if row.removing || !row.supported || row.recovery.is_some() || row.provisioning.is_some() {
        return None;
    }
    let image = offer?;
    let proposed = maintenance::offered_digest(&row.record, image, refresh)?;
    if !maintenance::installer_advertised(image) {
        crate::log::info("environment", "Ignoring the authenticated environment image offer: it does not advertise installer contract 1.");
        return None;
    }
    Some(proposed)
}

#[cfg(test)]
#[test]
fn settings_distinguishes_an_unsupported_installation_from_an_unsupported_offer() {
    use crate::environments::EnvironmentRecord;
    let record = EnvironmentRecord {
        extra: Default::default(),
        id: EnvironmentId::try_from("0".repeat(32)).unwrap(),
        name: EnvironmentName::try_from("work".to_owned()).unwrap(),
        engine_id: "test engine".into(),
        volume: "work-luna".into(),
        container_id: Some("a".repeat(64)),
        image_digest: format!("sha256:{}", "a".repeat(64)),
        image_version: 1,
    };
    let compatible = ImageDescriptor::update_test_offer(1);
    let incompatible = ImageDescriptor::update_test_offer(0);
    for (installed, offer, recreate, available) in
        [(false, &compatible, true, false), (true, &incompatible, false, false), (true, &compatible, false, true)]
    {
        let rows = vec![maintenance::Row {
            record: record.clone(),
            supported: installed,
            needs_core_refresh: false,
            recovery: None,
            provisioning: None,
            fingerprint: String::new(),
            removing: false,
            status: "Checking",
            probe_error: None,
            removable: false,
            forget_resources: None,
        }];
        let value = list_with_offer(None, true, Ok(rows), Ok(Some(offer)));
        let row = &value["environments"][0];
        assert_eq!(row["recreate"], recreate);
        assert_eq!(row["offeredDigest"].as_str().is_some(), available);
    }
    let rows = vec![maintenance::Row {
        record,
        supported: true,
        needs_core_refresh: true,
        recovery: None,
        provisioning: None,
        fingerprint: String::new(),
        removing: false,
        status: "Checking",
        probe_error: None,
        removable: false,
        forget_resources: None,
    }];
    let mut same = ImageDescriptor::update_test_offer(1);
    same.image_version = rows[0].record.image_version;
    same.digest.clone_from(&rows[0].record.image_digest);
    assert!(offered_update(&rows[0], Some(&same), rows[0].needs_core_refresh).is_some());
    let failed = list_with_offer(None, true, Ok(rows), Err("fixture channel signature failed"));
    assert_eq!(failed["updateError"], "fixture channel signature failed");
    assert!(failed["environments"][0]["offeredDigest"].is_null());
}

#[cfg(luna_test)]
fn fixture_image() -> Result<ImageDescriptor, String> {
    let local_image = || {
        let image = std::env::var("LUNA_TEST_ENVIRONMENT_IMAGE").map_err(|_| "Set LUNA_TEST_ENVIRONMENT_IMAGE to the test image ID")?;
        ImageDescriptor::local_test_image(&image)
    };
    #[cfg(windows)]
    {
        match std::env::var("LUNA_TEST_SIGNED_CREATION") {
            Ok(port) => crate::environments::provision_test::creation_fixture(
                port.parse().map_err(|_| "Invalid fixture registry port")?,
                image::PROXY_IMAGE,
            ),
            Err(_) => local_image(),
        }
    }
    #[cfg(not(windows))]
    local_image()
}

fn create_with<T>(
    name: EnvironmentName,
    select: impl FnOnce(&EnvironmentName) -> Result<ImageDescriptor, String>,
    create: impl FnOnce(EnvironmentName, &ImageDescriptor) -> Result<T, String>,
) -> Result<T, String> {
    let image = select(&name)?;
    create(name, &image)
}

#[cfg(test)]
#[test]
fn creation_passes_only_the_selectors_image_to_the_driver() {
    let name = || EnvironmentName::try_from("work".to_owned()).unwrap();
    let selected = ImageDescriptor::update_test_offer(1);
    let expected = format!("{selected:?}");
    assert_eq!(
        create_with(
            name(),
            |_| Ok(selected),
            |name, image| {
                assert_eq!(name.as_str(), "work");
                Ok(format!("{image:?}"))
            }
        )
        .unwrap(),
        expected
    );
    assert_eq!(
        create_with::<()>(name(), |_| Err("selector refused the image".into()), |_, _| panic!("unverified image reached the driver")),
        Err("selector refused the image".into()),
    );
}

pub(super) fn select(_name: &EnvironmentName) -> Result<ImageDescriptor, String> {
    #[cfg(luna_test)]
    {
        fixture_image()
    }
    #[cfg(not(luna_test))]
    {
        Driver::supported_engine()?;
        image::for_creation(_name)
    }
}

fn create(name: EnvironmentName, work: &work::Operation) -> Result<super::EnvironmentRecord, String> {
    create_with(name, select, |name, image| {
        let core = artifact::linux_core(env!("CARGO_PKG_VERSION"), artifact::TARGET)?;
        Driver::new()?.create(name, image, &core, Some(work))
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// `run` as the window's `action` on the environment.
    pub(in crate::environments) fn maintained(
        root: &std::path::Path,
        id: &EnvironmentId,
        action: Action,
        run: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        maintain(root, id, Kind::of(action), |_| run())
    }

    thread_local! {
        /// What `maintain` runs in place of `clean_images`.
        pub(super) static CLEANING: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    }

    /// The images are looked at once an environment is replaced and free
    /// again, and not after anything else.
    #[test]
    fn a_replacement_is_usable_before_the_previous_image_is_cleaned() {
        let _alone = crate::agents::stops_for_test();
        let root = tempfile::tempdir().unwrap();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(Target::insert(root.path(), entry).unwrap());
        let cleaned = std::rc::Rc::new(std::cell::Cell::new(0));
        let (count, path, of) = (cleaned.clone(), root.path().to_owned(), id.clone());
        CLEANING.set(Some(Box::new(move || {
            assert!(!target_busy(&of));
            drop(Target::open(&path, &of).expect("the target is free"));
            drop(Store::relay_gate(&path, &of, true).expect("a relay can start"));
            count.set(count.get() + 1);
        })));
        let replacement = || Kind::Replacement { wait: std::time::Duration::ZERO, abandoned: &|| false };
        maintain(root.path(), &id, replacement(), |_| Err::<(), _>("failed".into())).unwrap_err();
        maintain(root.path(), &id, Kind::of(Action::Stop), |_| Ok(())).unwrap();
        assert_eq!(cleaned.get(), 0);
        maintain(root.path(), &id, replacement(), |_| Ok(())).unwrap();
        assert_eq!(cleaned.get(), 1);
        CLEANING.set(None);
        super::super::monitor::returned(&id, false);
    }

    #[test]
    fn a_replacement_keeps_its_progress_and_result_for_the_next_window() {
        let id = EnvironmentId::try_from("e".repeat(32)).unwrap();
        let name = EnvironmentName::try_from("replace-test".to_owned()).unwrap();
        let original = Connection::default();
        let successor = Connection::default();
        let result = work::Operation::run(Some(id.clone()), name, maintenance::Progress::Updating, |operation| {
            original.disconnect();
            operation.phase(maintenance::Progress::Replacing);
            let snapshot = successor.run(Operation::Work)?;
            let progress = snapshot.as_array().unwrap().iter().find(|row| row["id"] == id.as_str()).unwrap();
            assert_eq!(progress["phase"], "replacing");
            assert!(progress["result"].is_null());
            Err::<(), _>("replacement refused".into())
        });
        let result = result.unwrap();
        assert_eq!(result["work"]["result"]["Err"], "replacement refused");
        let snapshot = successor.run(Operation::Work).unwrap();
        let outcome = snapshot.as_array().unwrap().iter().find(|row| row["id"] == id.as_str()).unwrap();
        assert_eq!(outcome["result"]["Err"], "replacement refused");
        assert_eq!(outcome["serial"], result["work"]["serial"]);
        assert_eq!(outcome["reported"], false);
        successor.run(Operation::ReportWork { serial: outcome["serial"].as_u64().unwrap() }).unwrap();
        let reopened = Connection::default().run(Operation::Work).unwrap();
        let outcome = reopened.as_array().unwrap().iter().find(|row| row["id"] == id.as_str()).unwrap();
        assert_eq!(outcome["reported"], true);
        work::forget(&id, None);
    }

    /// The making that failed had no ID: it goes by the name, of one whose
    /// removal had broken off too.
    #[test]
    fn a_removal_ends_the_failed_making_of_that_name() {
        use super::super::store::{Removal, RemovalPhase};
        let _alone = crate::agents::stops_for_test();
        for broke_off in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut entry = super::super::driver::test_creation_entry("made-badly");
            if broke_off {
                entry.volume_created = Some("then".into());
                entry.removal = Some(Removal { nonce: "a".repeat(32), phase: RemovalPhase::RemovingVolume, extra: Default::default() });
            }
            let (id, name) = (entry.record.id.clone(), entry.record.name.clone());
            drop(Target::insert(root.path(), entry).unwrap());
            let phase = maintenance::Progress::CheckingImage;
            work::Operation::run(None, name.clone(), phase, |_| Err::<(), _>("No room.".into())).unwrap();
            let failed = || work::snapshot().as_array().unwrap().iter().any(|row| row["name"] == name.as_str());
            assert!(failed());
            assert!(change(root.path(), &id, Action::Remove, |_| Err::<(), _>("Docker refused.".into())).is_err());
            assert!(failed(), "it is still there");
            change(root.path(), &id, Action::Remove, Target::remove).unwrap();
            assert!(!failed(), "gone with it, its removal broken off before: {broke_off}");
        }
    }

    #[test]
    fn library_review_is_native_only_and_works_without_docker() {
        for operation in [
            Operation::LibraryInbox,
            Operation::LibraryPage { id: "edit".into(), view: "view".into(), index: 0 },
            Operation::LibraryReview { id: "edit".into(), view: "view".into(), accept: true },
            Operation::LibraryPending,
            Operation::LibraryBatch,
            Operation::LibraryBatchFiles { id: "edit".into(), view: "view".into(), from: 100 },
            Operation::LibraryAcceptAll { token: "token".into(), ids: vec!["edit".into()] },
        ] {
            assert!(operation.allowed_on(false, false));
            assert!(!operation.allowed_on(true, true));
        }
        let docker = Operation::List { status: false, updates: false, refresh: None, only: None };
        assert!(docker.allowed_on(false, true));
        assert!(!docker.allowed_on(false, false));
        assert!(!docker.allowed_on(true, true));
    }

    #[test]
    fn explicit_quit_does_not_wait_for_unknown_guests() {
        let _alone = crate::agents::stops_for_test();
        assert!(shutdown(false, || Err("unknown".into())).is_err());
        let closing = shutdown(true, || panic!("Quit cannot depend on Docker Desktop")).unwrap();
        assert!(admit(&WORK, false).is_err());
        drop(closing);
    }

    #[test]
    fn quit_freezes_starts_and_times_out_without_abandoning_a_transaction() {
        let gate = Mutex::new(Activity::default());
        let job = admit(&gate, false).unwrap().named("building");
        let cond = std::sync::Condvar::new();
        assert!(freeze_for_quit(&gate, &cond, std::time::Duration::ZERO).err().unwrap().contains("building"));
        assert!(admit(&gate, false).is_ok());
        drop(job);
        let held = freeze_for_quit(&gate, &cond, std::time::Duration::ZERO).unwrap();
        assert!(admit(&gate, false).is_err());
        drop(held);
        assert!(admit(&gate, false).is_ok());
    }

    #[test]
    fn shutdown_and_pending_operations_exclude_one_another() {
        let gate = Mutex::new(Activity::default());
        let a = admit(&gate, false).unwrap();
        let b = admit(&gate, false).unwrap();
        assert!(admit(&gate, true).is_err());
        drop(a);
        assert!(admit(&gate, true).is_err());
        drop(b);
        let stop = admit(&gate, true).unwrap();
        assert!(admit(&gate, false).is_err());
        drop(stop);
        assert!(admit(&gate, false).is_ok());
    }

    #[test]
    fn reservations_are_single_use_and_scoped_to_the_owner_and_generation() {
        let _alone = crate::agents::stops_for_test();
        let id = super::super::fresh_id();
        let owner = Connection::default();
        let other = Connection::default();
        let old = owner.reserve(&id, "old".into()).unwrap();
        assert!(busy());
        assert!(seal(false).is_err());
        let current = owner.reserve(&id, "new".into()).unwrap();
        let stale = format!("another-{}", crate::ipc::incarnation());
        owner.run(Operation::Cancel { id: id.clone(), generation: current, incarnation: stale.clone() }).unwrap();
        assert_eq!(owner.run(Operation::Prepare { id: id.clone(), generation: current, incarnation: stale }).unwrap_err(), CHANGED);
        owner.cancel(&id, old);
        other.cancel(&id, current);
        assert!(other.prepare(&id, current, || panic!("wrong owner")).is_err());
        assert!(owner.prepare(&id, old, || panic!("stale generation")).is_err());
        assert_eq!(owner.prepare(&id, current, || Err("setup failed".into())).unwrap_err(), "setup failed");
        assert!(owner.prepare(&id, current, || panic!("second attempt")).is_err());
        let next = owner.reserve(&id, "again".into()).unwrap();
        owner.disconnect();
        assert!(owner.prepare(&id, next, || panic!("window gone")).is_err());
        assert!(owner.reserve(&id, "late".into()).is_err());
    }

    #[test]
    fn maintenance_revokes_a_pending_attachment_only_after_taking_the_lock() {
        let _alone = crate::agents::stops_for_test();
        let root = tempfile::tempdir().unwrap();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        let held = Target::insert(root.path(), entry).unwrap();
        let owner = Connection::default();
        let pending = owner.reserve(&id, "pending".into()).unwrap();
        let run = || {
            maintain(root.path(), &id, Kind::Immediate, |_| {
                assert!(pending_maintenance().contains(&id));
                assert!(owner.reserve(&id, "busy".into()).is_err());
                Ok(())
            })
        };
        assert!(run().unwrap_err().contains("in progress"));
        assert_eq!(owner.prepare(&id, pending, || Err("still current".into())).unwrap_err(), "still current");
        drop(held);
        let pending = owner.reserve(&id, "next".into()).unwrap();
        run().unwrap();
        assert!(!pending_maintenance().contains(&id));
        assert!(owner.prepare(&id, pending, || panic!("maintenance invalidated the claim")).is_err());
    }

    #[test]
    fn a_replacement_waits_for_a_busy_target_and_gives_up_at_the_end_of_the_wait() {
        let _alone = crate::agents::stops_for_test();
        let root = tempfile::tempdir().unwrap();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        let held = Target::insert(root.path(), entry).unwrap();
        let wait = |wait: std::time::Duration, abandoned: &dyn Fn() -> bool| {
            maintain(root.path(), &id, Kind::Replacement { wait, abandoned }, |target| Ok(target.entry.record.id.clone()))
        };
        // Never freed: refused with the same words as without a wait.
        let started = std::time::Instant::now();
        let refused = wait(std::time::Duration::from_millis(300), &|| false).unwrap_err();
        assert_eq!(refused, BUSY);
        assert!(started.elapsed() >= std::time::Duration::from_millis(300));
        // A window that went away stops waiting at once.
        let started = std::time::Instant::now();
        assert_eq!(wait(std::time::Duration::from_secs(30), &|| true).unwrap_err(), BUSY);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // A target freed during the wait is taken, and the record read after it.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(250));
                drop(held);
            });
            assert_eq!(wait(std::time::Duration::from_secs(20), &|| false).unwrap(), id);
        });
        // One whose window leaves during the wait replaces nothing.
        let held = Mutex::new(Some(Target::open(root.path(), &id).unwrap()));
        // Asked the first time, the window is there and the target comes free.
        let left = || held.lock().unwrap().take().is_none();
        assert_eq!(wait(std::time::Duration::from_secs(20), &left).unwrap_err(), CHANGED);
        drop(Target::open(root.path(), &id).unwrap());
        // Stop, Remove and Start never wait.
        super::super::monitor::returned(&id, false);
        let held = Target::open(root.path(), &id).unwrap();
        for kind in [Kind::Immediate, Kind::Start] {
            let started = std::time::Instant::now();
            assert_eq!(maintain(root.path(), &id, kind, |_| Ok(())).unwrap_err(), BUSY);
            assert!(started.elapsed() < std::time::Duration::from_secs(5));
        }
        assert!(!super::super::monitor::hushed(&id), "a refused Start hides nothing");
        drop(held);
    }

    #[test]
    fn a_replacement_and_a_start_hide_the_control_error_and_a_failure_shows_it_at_once() {
        let _alone = crate::agents::stops_for_test();
        let root = tempfile::tempdir().unwrap();
        let entry = super::super::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(Target::insert(root.path(), entry).unwrap());
        let replacement = || Kind::Replacement { wait: std::time::Duration::ZERO, abandoned: &|| false };
        for kind in [replacement as fn() -> Kind<'static>, || Kind::of(Action::Start)] {
            let run = |outcome: Result<(), String>| {
                maintain(root.path(), &id, kind(), |_| {
                    assert!(super::super::monitor::hushed(&id));
                    outcome
                })
            };
            assert_eq!(run(Err("failed".into())).unwrap_err(), "failed");
            assert!(!super::super::monitor::hushed(&id));
            run(Ok(())).unwrap();
            assert!(super::super::monitor::hushed(&id));
            // A Stop that fails in that minute leaves nothing hidden.
            maintain(root.path(), &id, Kind::of(Action::Stop), |_| Err::<(), _>("failed".into())).unwrap_err();
            assert!(!super::super::monitor::hushed(&id));
        }
        maintain(root.path(), &id, Kind::Immediate, |_| {
            assert!(!super::super::monitor::hushed(&id));
            Ok(())
        })
        .unwrap();
        assert!(!super::super::monitor::hushed(&id));
    }

    #[test]
    fn the_coordinator_refuses_caller_supplied_docker_targets() {
        let id = "a".repeat(32);
        for args in [json!({"op":"Attach","id":id,"container":"other"}), json!({"op":"Create","name":"../work"}), json!({"op":"shutdown"})]
        {
            assert!(Connection::default().dispatch(args).unwrap_err().contains("bad arguments"));
        }
    }
}
