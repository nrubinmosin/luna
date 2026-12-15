//! One independent control pipe and retry schedule per guest. Heartbeats
//! can veto replacement. Only a fresh decision under admission permits it.
use super::{
    control::{Link, Sealed},
    driver::{Driver, LOST},
    store::{Entry, Store},
    EnvironmentId,
};
use std::collections::HashMap;
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const FRESH: Duration = Duration::from_secs(20);
const BEAT: Duration = Duration::from_secs(4);
const UNKNOWN: &str = "A Docker environment is busy or its state cannot be confirmed.";
const FAILED: &str = "The control observer stopped. Luna will retry.";
const RETRY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Fleet {
    checked: Option<Instant>,
    targets: HashMap<EnvironmentId, Target>,
}

struct Worker {
    commands: mpsc::Sender<Command>,
    thread: std::thread::JoinHandle<()>,
}

#[derive(Default)]
struct Target {
    receipt: Vec<u8>,
    report: Arc<Mutex<Observation>>,
    worker: Option<Worker>,
    retry: Option<Instant>,
    delay: Duration,
}

type Decision = Result<Option<Sealed>, String>;
enum Command {
    Wake,
    Check(bool, mpsc::Sender<Decision>),
    WindDown(Instant, mpsc::Sender<Result<(), String>>),
}

#[derive(Default)]
struct Observation {
    connected: bool,
    valid_after: Option<Instant>,
    idle_until: Option<Instant>,
    reason: Option<&'static str>,
}

impl Observation {
    fn fresh_idle(&self) -> bool {
        self.idle_until.is_some_and(|until| Instant::now() < until)
    }

    fn set(&mut self, id: &EnvironmentId, started: Instant, idle_for: Option<Duration>, reason: Option<&'static str>) {
        if self.valid_after.is_some_and(|t| t >= started) {
            return;
        }
        self.idle_until = idle_for.map(|duration| started + duration);
        if let Some(why) = reason.filter(|why| Some(*why) != self.reason) {
            crate::log::warn("core", &format!("guest control for {}: {why}", id.as_str()));
        }
        self.reason = reason;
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
        self.report().set(id, Instant::now(), None, Some(FAILED));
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

    fn reconcile(&mut self, entries: Vec<Entry>) {
        let mut next = HashMap::new();
        for entry in entries {
            let id = entry.record.id.clone();
            let Ok(receipt) = serde_json::to_vec(&entry) else {
                self.checked = None;
                return;
            };
            let mut target = self
                .targets
                .remove(&id)
                .filter(|target| target.receipt == receipt)
                .unwrap_or_else(|| Target { receipt, ..Target::default() });
            let report = Arc::clone(&target.report);
            target.supervise(&id, || {
                let (commands, rx) = mpsc::channel();
                let thread = std::thread::Builder::new().name("luna-guest-control".into()).spawn(move || observe(entry, report, rx))?;
                Ok(Worker { commands, thread })
            });
            next.insert(id, target);
        }
        self.targets = next;
        self.checked = Some(Instant::now());
    }

    fn checks(&self) -> Result<Checks, String> {
        if self.holds() {
            return Err(UNKNOWN.into());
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
    let snapshot = Store::snapshot(&crate::paths::data_dir());
    let mut fleet = FLEET.lock().unwrap_or_else(|e| e.into_inner());
    let Some(fleet) = fleet.as_mut() else { return };
    match snapshot {
        Ok(entries) => fleet.reconcile(entries),
        Err(_) => fleet.checked = None,
    }
}

pub(super) fn held() -> bool {
    FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(Fleet::holds)
}

pub(super) fn reason(id: &EnvironmentId) -> Option<&'static str> {
    FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.targets.get(id)?.report().reason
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
    decide(checks)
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
            if let Some(sealed) = answer.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(|_| UNKNOWN)?? {
                seals.push(sealed);
            }
        }
    }
    if seals.iter().all(Sealed::valid) {
        Ok(seals)
    } else {
        Err(UNKNOWN.into())
    }
}

pub(super) fn invalidate(id: &EnvironmentId) {
    if let Some(target) = FLEET.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f.targets.get(id)) {
        let mut report = target.report();
        report.valid_after = Some(Instant::now());
        report.idle_until = None;
        let _ = target.send(Command::Wake);
    }
}

fn poll(entry: &Entry, link: &mut Option<Link>) -> Result<bool, String> {
    if link.is_none() {
        *link = Driver::observe(entry)?;
    }
    match link {
        Some(link) => Ok(link.status()?.free()),
        None => Ok(true),
    }
}

// Never echo Docker stderr or any guest-supplied payload to the log or UI.
fn reason_for(error: &str) -> &'static str {
    match error {
        LOST => LOST,
        "Docker Desktop is unavailable." => "Docker Desktop is unavailable.",
        _ if error.contains("needs Refresh") => "Guest control needs Refresh.",
        _ => "Unable to verify guest control. Check Docker Desktop and the environment in Settings.",
    }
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

    fn failure(&mut self) -> Duration {
        self.healthy = None;
        self.delay = (self.delay * 2).clamp(RETRY, Duration::from_secs(60));
        self.delay
    }
}

fn dispatch_wind_down(until: Instant, send: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if Instant::now() >= until {
        return Err(UNKNOWN.into());
    }
    send()
}

fn observe(entry: Entry, report: Arc<Mutex<Observation>>, rx: mpsc::Receiver<Command>) {
    let id = &entry.record.id;
    let mut link: Option<Link> = None;
    let mut retry = Backoff::default();
    let mut inactive = Duration::ZERO;
    let mut wait = Duration::ZERO;
    loop {
        let started;
        let result = match rx.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(Command::Check(expected_live, reply)) => {
                // Do not reconnect a lost live link under the last idle
                // heartbeat. Stopped and coreless receipts need a new probe.
                let decision = match (expected_live, link.take()) {
                    (true, Some(live)) => live.seal().map(Some),
                    (false, None) => Driver::observe(&entry).and_then(|found| match found {
                        None => Ok(None),
                        Some(_) => Err(UNKNOWN.into()),
                    }),
                    _ => Err(UNKNOWN.into()),
                };
                if !matches!(decision, Ok(None)) {
                    report.lock().unwrap_or_else(|e| e.into_inner()).idle_until = None;
                    wait = RETRY;
                }
                let _ = reply.send(decision);
                continue;
            }
            Ok(Command::WindDown(until, reply)) => {
                let _ = reply.send(dispatch_wind_down(until, || {
                    link.take().ok_or_else(|| UNKNOWN.to_owned()).and_then(|mut live| live.wind_down())
                }));
                wait = RETRY;
                report.lock().unwrap_or_else(|e| e.into_inner()).idle_until = None;
                continue;
            }
            command => {
                if matches!(command, Ok(Command::Wake)) {
                    // A UI reattachment must not tear down a live control pipe.
                    inactive = Duration::ZERO;
                }
                started = Instant::now();
                let previous = link.is_some();
                let result = poll(&entry, &mut link);
                if result.is_ok() && !previous && link.is_some() {
                    crate::log::info("core", &format!("guest control connected for {}", id.as_str()));
                }
                result
            }
        };
        let mut record = report.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(idle) => {
                record.connected = link.is_some();
                retry.success(record.connected);
                inactive = if link.is_some() { Duration::ZERO } else { inactive_delay(id, inactive) };
                wait = inactive.max(BEAT);
                record.set(id, started, idle.then_some(inactive + FRESH), None);
            }
            Err(error) => {
                record.set(id, started, None, Some(reason_for(&error)));
                drop(record);
                link = None;
                wait = retry.failure();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let fleet = Fleet { checked: Some(Instant::now()), targets: HashMap::from([(id, target)]) };
            assert!(!fleet.holds());
            assert!(decide(fleet.checks().unwrap()).is_err());
        }
    }

    #[test]
    fn expired_wind_down_is_never_sent() {
        assert!(dispatch_wind_down(Instant::now(), || panic!("sent after timeout")).is_err());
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
    fn repeated_evictions_back_off_until_the_link_is_stable() {
        let mut retry = Backoff::default();
        for seconds in [2, 4, 8, 16, 32, 60, 60] {
            retry.success(true);
            assert_eq!(retry.failure(), Duration::from_secs(seconds));
        }
        retry.healthy = Some(Instant::now() - FRESH);
        retry.success(true);
        assert_eq!(retry.failure(), RETRY);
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
