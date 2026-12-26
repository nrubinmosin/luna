//! The Library's own way into a guest: a control link and a thread beside the
//! observer's, so that a delivery the guest's disk is slow over holds up no
//! heartbeat, no wind-down and no seal. One per guest, started by the observer
//! once its own link stands, nudged after each settings delivery and shut with
//! that link. At most one exchange is on its way, and at most one more is due.
use super::{kind, Backoff, FRESH, RETRY};
use crate::corelink::transport::RelayStop;
use crate::environments::{
    control::{Link, CLOSED},
    driver::{Driver, ObserveError},
    store::Entry,
    EnvironmentId,
};
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long whatever needs the guest still lets an exchange end. Past it one
/// side may still be writing, and nothing is kept waiting for that.
pub(super) const LET_GO: Duration = Duration::from_secs(2);
const UNANSWERED: &str = "Library failed · No answer from the environment, retrying";

#[derive(Default)]
struct Pass {
    shut: bool,
    crossing: bool,
    relay: Option<RelayStop>,
    said: Option<String>,
}

/// What each exchange with the guest's Library passes, its writes on This PC
/// included. Shut, it lets none begin, sends nothing more of one on its way,
/// and saves nothing that comes back.
#[derive(Default)]
pub(in crate::environments) struct Gate {
    pass: Mutex<Pass>,
    quiet: Condvar,
}

pub(in crate::environments) struct Crossing<'a>(&'a Gate);

impl Drop for Crossing<'_> {
    fn drop(&mut self) {
        self.0.pass().crossing = false;
        self.0.quiet.notify_all();
    }
}

impl Gate {
    fn pass(&self) -> MutexGuard<'_, Pass> {
        self.pass.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn open(&self) -> bool {
        !self.pass().shut
    }

    /// One exchange, until what came back is on disk. None: the gate is shut.
    pub fn enter(&self) -> Option<Crossing<'_>> {
        let mut pass = self.pass();
        if pass.shut {
            return None;
        }
        pass.crossing = true;
        Some(Crossing(self))
    }

    /// Takes the link's relay, to cut it as the gate shuts. False: it is shut.
    fn hold(&self, relay: RelayStop) -> bool {
        let mut pass = self.pass();
        if pass.shut {
            return false;
        }
        pass.relay = Some(relay);
        true
    }

    /// Shuts it for good. False where an exchange is still on its way after
    /// `within`.
    fn shut(&self, within: Duration) -> bool {
        let mut pass = self.pass();
        pass.shut = true;
        if !within.is_zero() {
            pass = self.quiet.wait_timeout_while(pass, within, |pass| pass.crossing).unwrap_or_else(|e| e.into_inner()).0;
        }
        !pass.crossing
    }

    /// Ends the link's relay. What the guest does with an offer it has is not
    /// known from then on.
    fn cut(&self) {
        let relay = self.pass().relay.take();
        if let Some(relay) = relay {
            relay.close();
        }
    }
}

/// The gate of each environment's lane. Maintenance shuts it here, as the
/// observer that has the lane may be in a Docker call. Held for a moment only.
static GATES: LazyLock<Mutex<HashMap<EnvironmentId, Arc<Gate>>>> = LazyLock::new(Default::default);

fn gates() -> MutexGuard<'static, HashMap<EnvironmentId, Arc<Gate>>> {
    GATES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends the Library's exchange with a guest that maintenance has taken, and
/// that `carry` begins none with any more. False: it goes on after `LET_GO`.
/// With `cut` it loses its link then. Without, it ends by itself, and until it
/// has, the next to ask is told the same.
pub(in crate::environments) fn settle_for_maintenance(id: &EnvironmentId, cut: bool) -> bool {
    let Some(gate) = gates().get(id).cloned() else { return true };
    let ended = gate.shut(LET_GO);
    if ended || cut {
        gate.cut();
    }
    ended
}

/// The Library's turn, after the settings it is laid out by. None begins while
/// Luna has the environment under maintenance: `busy` is asked under the lock
/// that `settle_for_maintenance` takes after it is so.
pub(super) fn carry(
    lane: &mut Option<Lane>,
    id: &EnvironmentId,
    busy: impl FnOnce(&EnvironmentId) -> bool,
    begin: impl FnOnce() -> std::io::Result<Lane>,
) {
    // Its drop takes the lock.
    if lane.as_ref().is_some_and(Lane::over) {
        *lane = None;
    }
    let mut gates = gates();
    if busy(id) {
        return;
    }
    if lane.is_none() {
        *lane = begin().inspect_err(|e| crate::log::warn("core", &format!("the Library link to {}: {e}", id.as_str()))).ok();
        if let Some(lane) = lane {
            gates.insert(id.clone(), Arc::clone(&lane.gate));
        }
    }
    if let Some(lane) = lane {
        lane.nudge();
    }
}

/// When the next turn may be. A guest that answers and then hangs up is not
/// well yet: only a link that stood for `FRESH` clears the delay.
#[derive(Default)]
struct Pace {
    retry: Backoff,
    missed: bool,
    wait: Option<Instant>,
}

impl Pace {
    fn due(&self) -> bool {
        self.wait.is_none_or(|until| Instant::now() >= until)
    }

    fn went(&mut self) {
        self.retry.success(true);
        self.missed &= !self.retry.delay.is_zero();
    }

    /// How long the next turn waits, and whether the one before it failed too.
    fn failed(&mut self, error: &ObserveError) -> (Duration, bool) {
        let wait = self.retry.failure(error).max(RETRY * 15);
        self.wait = Some(Instant::now() + wait);
        (wait, std::mem::replace(&mut self.missed, true))
    }
}

pub(super) struct Lane {
    gate: Arc<Gate>,
    due: mpsc::SyncSender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Lane {
    /// The lane of the guest whose core the observer reached as `incarnation`.
    pub fn to(entry: &Entry, incarnation: &str) -> std::io::Result<Self> {
        let mut courier = Courier { entry: entry.clone(), incarnation: incarnation.into(), link: None };
        Self::start(entry.record.id.as_str(), move |gate| courier.turn(gate))
    }

    /// `turn` says how the Library stands, or why the link is gone.
    pub(super) fn start(id: &str, mut turn: impl FnMut(&Gate) -> Result<String, ObserveError> + Send + 'static) -> std::io::Result<Self> {
        let gate = Arc::new(Gate::default());
        let (due, rx) = mpsc::sync_channel(1);
        let (inner, id) = (Arc::clone(&gate), id.to_owned());
        let thread = std::thread::Builder::new().name("luna-guest-library".into()).spawn(move || {
            let mut pace = Pace::default();
            while rx.recv().is_ok() && inner.open() {
                if !pace.due() {
                    continue;
                }
                match turn(&inner) {
                    Ok(said) => {
                        inner.pass().said = Some(said);
                        pace.went();
                    }
                    // Cut by the observer, which says itself why it let go.
                    Err(_) if !inner.open() => return,
                    Err(error) => {
                        inner.pass().said = Some(UNANSWERED.into());
                        let line = format!("the Library link to {id}: {}", kind(&error));
                        // The link can go with a guest that the observer finds
                        // gone a moment later.
                        if pace.failed(&error).1 {
                            crate::log::warn("core", &line);
                        } else {
                            crate::log::info("core", &line);
                        }
                    }
                }
            }
        })?;
        Ok(Self { gate, due, thread })
    }

    /// A turn is due. One that is on its way is followed by a single other.
    pub fn nudge(&self) {
        let _ = self.due.try_send(());
    }

    /// It has no further turn, and none on its way.
    pub fn over(&self) -> bool {
        let pass = self.gate.pass();
        self.thread.is_finished() || pass.shut && !pass.crossing
    }

    pub fn said(&self) -> Option<String> {
        self.gate.pass().said.clone()
    }

    /// Ends the lane before the guest is to stay still. False: the guest or
    /// This PC may still be writing what they exchanged.
    pub fn settle(self) -> bool {
        self.gate.shut(LET_GO)
    }
}

/// Not joined: its thread may be in a Docker call or wait for This PC's own
/// Library. It finds the gate shut and sends and saves nothing more.
impl Drop for Lane {
    fn drop(&mut self) {
        self.gate.shut(Duration::ZERO);
        self.gate.cut();
        gates().retain(|_, gate| !Arc::ptr_eq(gate, &self.gate));
    }
}

struct Courier {
    entry: Entry,
    incarnation: String,
    /// With the time it was made.
    link: Option<(Link, Instant)>,
}

/// The link of the last turn, while the guest keeps it. One that stood and was
/// then hung up on, as it was silent while the observer had something else to
/// do, is made again. One lost before that is a failure: each new one costs an
/// inspection and a `docker exec`.
fn kept<L>(link: Option<(L, Instant)>, intact: impl FnOnce(&L) -> bool) -> Result<Option<(L, Instant)>, ObserveError> {
    match link {
        Some((link, since)) if !intact(&link) => {
            if since.elapsed() >= FRESH {
                Ok(None)
            } else {
                Err(ObserveError::Control(CLOSED.into()))
            }
        }
        link => Ok(link),
    }
}

impl Courier {
    fn turn(&mut self, gate: &Gate) -> Result<String, ObserveError> {
        let (mut link, since) = match kept(self.link.take(), Link::intact)? {
            Some(link) => link,
            None => {
                // Never a start: only a core that runs is attached to. The
                // observer has its link, so none here, or another core, is a
                // guest that is not well.
                let link = Driver::observe(&self.entry, false, &mut false)?.filter(|link| link.incarnation() == self.incarnation);
                let link = link.filter(|link| gate.hold(link.stopper())).ok_or_else(|| ObserveError::Control(CLOSED.into()))?;
                (link, Instant::now())
            }
        };
        let said = link.library(gate, self.entry.record.id.as_str(), self.entry.record.name.as_str())?;
        if crate::environments::seed::takes_hooks(&self.entry) {
            link.hooks(gate)?;
        }
        self.link = Some((link, since));
        Ok(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn turns_never_overlap_and_those_due_meanwhile_are_one() {
        let (begun, turns) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let lane = Lane::start("a", move |gate| {
            let _crossing = gate.enter().unwrap();
            begun.send(()).unwrap();
            wait.recv().unwrap();
            Ok("Library applied".into())
        })
        .unwrap();
        lane.nudge();
        turns.recv_timeout(Duration::from_secs(10)).unwrap();
        (0..5).for_each(|_| lane.nudge());
        assert!(turns.try_recv().is_err() && lane.said().is_none());
        go.send(()).unwrap();
        turns.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(lane.said().as_deref(), Some("Library applied"));
        go.send(()).unwrap();
        assert!(turns.recv_timeout(Duration::from_millis(100)).is_err(), "five nudges were one turn");
    }

    #[test]
    fn a_seal_waits_only_a_moment_and_nothing_is_sent_or_saved_after_it() {
        let (begun, turns) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let (told, after) = mpsc::channel();
        let slow = Lane::start("a", move |gate| {
            let crossing = gate.enter().unwrap();
            begun.send(()).unwrap();
            wait.recv().unwrap();
            drop(crossing);
            told.send((gate.open(), gate.enter().is_some())).unwrap();
            Ok("Library applied".into())
        })
        .unwrap();
        slow.nudge();
        turns.recv_timeout(Duration::from_secs(10)).unwrap();
        let asked = Instant::now();
        assert!(!slow.settle(), "the guest may still be writing");
        assert!(asked.elapsed() >= LET_GO && asked.elapsed() < LET_GO * 3);
        go.send(()).unwrap();
        assert_eq!(after.recv_timeout(Duration::from_secs(10)).unwrap(), (false, false));

        // One at rest holds up no decision.
        let lane = Lane::start("a", |_| Ok("Library applied".into())).unwrap();
        lane.nudge();
        until("no turn", || lane.said().is_some());
        let asked = Instant::now();
        assert!(lane.settle());
        assert!(asked.elapsed() < LET_GO);
    }

    /// A lane whose one exchange lasts until told, as `carry` begins it for
    /// `id`, and that has it on its way.
    fn begun(id: &EnvironmentId) -> (Lane, mpsc::Sender<()>) {
        let (go, wait) = mpsc::channel::<()>();
        let mut lane = None;
        let start = || {
            Lane::start(id.as_str(), move |gate| {
                let _crossing = gate.enter();
                let _ = wait.recv();
                Ok("Library applied".into())
            })
        };
        carry(&mut lane, id, |_| false, start);
        let lane = lane.unwrap();
        until("no turn", || lane.gate.pass().crossing);
        (lane, go)
    }

    fn id() -> EnvironmentId {
        crate::secret::random_hex(16).try_into().unwrap()
    }

    #[test]
    fn maintenance_ends_the_exchange_and_none_begins_until_it_is_over() {
        let id = id();
        assert!(settle_for_maintenance(&id, false), "nothing is on its way");
        let (lane, go) = begun(&id);
        // A removal leaves it to end by itself, and is refused until it has.
        assert!(!settle_for_maintenance(&id, false));
        assert!(!settle_for_maintenance(&id, false), "still the same exchange");
        let mut lane = Some(lane);
        carry(&mut lane, &id, |_| true, || panic!("begun under maintenance"));
        go.send(()).unwrap();
        assert!(settle_for_maintenance(&id, false));
        until("the lane stays", || lane.as_ref().is_none_or(Lane::over));
        carry(&mut lane, &id, |_| true, || panic!("begun under maintenance"));
        assert!(lane.is_none() && !gates().contains_key(&id));
        // Another, once it is over.
        carry(&mut lane, &id, |_| false, || Lane::start("a", |_| Ok("Library applied".into())));
        until("no turn", || lane.as_ref().unwrap().said().is_some());
    }

    /// A removal saves the environment's edits, and a delivery cut in two would
    /// have it offer to discard them. Whatever else ends it leaves that to the
    /// seal.
    #[test]
    fn a_removal_is_refused_while_the_library_is_on_its_way_and_a_stop_goes_on() {
        use crate::environments::{coordinator::tests::maintained, driver::lifecycle::Action, said, update};
        let _alone = crate::agents::stops_for_test();
        let root = tempfile::tempdir().unwrap();
        let entry = crate::environments::driver::test_creation_entry("work");
        let id = entry.record.id.clone();
        drop(crate::environments::store::Target::insert(root.path(), entry).unwrap());
        let (lane, go) = begun(&id);
        let removed = maintained(root.path(), &id, Action::Remove, || panic!("removed under a delivery"));
        assert_eq!(removed.unwrap_err(), update::LIBRARY);
        let relayed = format!("{}{}", said::REFUSED, update::UNNAMED);
        let stopped = maintained(root.path(), &id, Action::Stop, || Err(relayed.clone()));
        assert_eq!(said::in_words(stopped.unwrap_err()), update::LIBRARY);
        go.send(()).unwrap();
        until("the lane stays", || lane.over());
        maintained(root.path(), &id, Action::Remove, || Ok(())).unwrap();
        // Then the guest is refused over something else.
        assert_eq!(maintained(root.path(), &id, Action::Stop, || Err(relayed.clone())).unwrap_err(), relayed);
    }

    /// The window can hold This PC's own Library, for which what came back then
    /// waits: the exchange is not over before it is saved.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_exchange_lasts_until_what_came_back_is_saved() {
        use crate::environments::control::tests::with_receipt;
        let (saving, saves) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let gate = Arc::new(Gate::default());
        let inner = Arc::clone(&gate);
        let turn = std::thread::spawn(move || {
            with_receipt(b"{}").offer(&inner, crate::library::exchange::Cursor::connected(), b"{}", |_, bytes| {
                assert_eq!(bytes, b"{}");
                saving.send(()).unwrap();
                wait.recv().unwrap();
                inner.open().then(|| "Library applied".into())
            })
        });
        saves.recv_timeout(Duration::from_secs(10)).unwrap();
        let asked = Instant::now();
        assert!(!gate.shut(LET_GO), "it is not on disk");
        assert!(asked.elapsed() < LET_GO * 3);
        go.send(()).unwrap();
        assert_eq!(turn.join().unwrap().unwrap_err(), CLOSED, "nothing is saved after that");
        assert!(gate.shut(LET_GO));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_turn_of_the_hooks_lasts_from_its_first_note_to_its_last() {
        use crate::environments::control::tests::with_receipt;
        let gate = Arc::new(Gate::default());
        let inner = Arc::clone(&gate);
        let mut turn = None;
        crate::library::hooks_held_for_test(&"b".repeat(32), || {
            turn = Some(std::thread::spawn(move || with_receipt(b"{}").hooks(&inner)));
            until("it writes outside the exchange", || gate.pass().crossing);
            assert!(!gate.shut(LET_GO));
        });
        assert_eq!(turn.unwrap().join().unwrap().unwrap_err(), CLOSED, "nothing is sent any more");
        assert!(gate.shut(LET_GO));
    }

    #[test]
    fn a_guest_that_answers_and_hangs_up_is_asked_ever_less_often() {
        let cut = ObserveError::Control(CLOSED.into());
        let mut pace = Pace::default();
        let waits: Vec<_> = (0..7)
            .map(|_| {
                pace.went();
                pace.failed(&cut)
            })
            .collect();
        assert_eq!(waits[0], (RETRY * 15, false));
        assert_eq!(waits[6], (Duration::from_secs(60), true));
        assert!(!pace.due());
        // A link that stood is well again.
        pace.retry.healthy = Instant::now().checked_sub(FRESH);
        pace.went();
        assert_eq!(pace.failed(&cut), (RETRY * 15, false));

        // So is one that was silent for long; one lost before that is not.
        let now = Instant::now();
        assert!(matches!(kept(Some(((), now)), |()| true), Ok(Some(_))));
        assert!(matches!(kept::<()>(None, |()| panic!()), Ok(None)));
        assert!(kept(Some(((), now)), |()| false).is_err());
        assert!(matches!(kept(Some(((), now.checked_sub(FRESH).unwrap())), |()| false), Ok(None)));
    }

    #[test]
    fn a_dropped_lane_ends_and_a_failed_turn_waits_before_the_next() {
        let turns = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = Arc::clone(&turns);
        let lane = Lane::start("a", move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err(ObserveError::Control("cut".into()))
        })
        .unwrap();
        lane.nudge();
        until("no turn", || lane.said().is_some());
        assert_eq!(lane.said().as_deref(), Some(UNANSWERED));
        lane.nudge();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(turns.load(std::sync::atomic::Ordering::Relaxed), 1);
        let gate = Arc::clone(&lane.gate);
        drop(lane);
        assert!(gate.enter().is_none());
        until("the thread stays", || Arc::strong_count(&gate) == 1);
    }
}
