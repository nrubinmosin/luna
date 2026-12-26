//! Power stays local to This PC. A guest reports work and lends admission
//! to one control connection. No guest message names an OS action.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Holder {
    pub target: String,
    pub name: String,
    pub reason: String,
    pub processes: Vec<String>,
    pub waiting: bool,
    /// Its name and reason are words of This PC's Luna, not a guest's: only
    /// those go into the log (rule.rs `blockers`). Not sent.
    #[serde(skip)]
    pub ours: bool,
}

impl Holder {
    pub fn line(&self) -> String {
        let processes = if self.processes.is_empty() { String::new() } else { format!(" ({})", self.processes.join(", ")) };
        format!("{} · {} — {}{processes}", self.target, self.name, self.reason)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pulse {
    pub incarnation: String,
    pub epoch: u64,
    pub closing: bool,
    pub number: u64,
    pub stamp: u64,
    pub active: u32,
    pub waiting: u32,
    pub admitted: u32,
    pub pending: u32,
    pub holders: Vec<Holder>,
}

const MAX: usize = 96;
const NAMES: usize = 4;
/// Whether a character may go on a line of the log, a notice or the window:
/// no control, no direction mark.
pub(crate) fn safe(c: char) -> bool {
    !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}

#[cfg(target_os = "linux")]
fn bounded(s: &str) -> String {
    s.char_indices().take_while(|(i, c)| i + c.len_utf8() <= MAX).map(|(_, c)| if safe(c) { c } else { ' ' }).collect()
}

impl Pulse {
    pub fn valid(&self) -> bool {
        let plain = |s: &String| s.len() <= MAX && s.chars().all(safe);
        self.number != 0
            && self.waiting <= self.active
            && self.active <= 100_000
            && self.pending <= 100_000
            && self.admitted <= 100_000
            && self.holders.len() == (self.active as usize).min(NAMES)
            && self.holders.iter().all(|h| {
                h.target.is_empty() && plain(&h.name) && plain(&h.reason) && h.processes.len() <= 2 && h.processes.iter().all(plain)
            })
    }

    pub fn quiet(&self) -> bool {
        self.active == 0 && self.admitted == 0 && self.pending == 0
    }

    pub fn add(&self, name: &str, summary: &mut Summary) {
        summary.busy += self.active as usize;
        summary.waiting += self.waiting as usize;
        summary.remote.extend(self.holders.iter().cloned().map(|mut h| {
            h.target = name.into();
            h
        }));
        if self.active as usize > self.holders.len() {
            summary.remote.push(Holder {
                target: name.into(),
                name: "Other sessions".into(),
                reason: format!("{} active", self.active as usize - self.holders.len()),
                ours: true,
                ..Default::default()
            });
        }
        if self.admitted != 0 || self.pending != 0 {
            hold(summary, name, &format!("{} admitted calls, {} pending starts or notices", self.admitted, self.pending));
        }
    }
}

pub(crate) fn hold(summary: &mut Summary, target: &str, reason: &str) {
    summary.busy += 1;
    let holder = Holder { target: target.into(), name: "Environment".into(), reason: reason.into(), ours: true, ..Default::default() };
    summary.remote.push(holder);
}

pub(crate) fn combined(mut board: Summary) -> Summary {
    crate::environments::monitor::add_activity(&mut board);
    if board.busy > 0 {
        board.idle_since_ms = None;
    }
    board
}

// Rule generations are independent of wall time. The low bit requests
// drain. Pollers never take the power mutex while holding a fleet lock.
static EPOCH: AtomicU64 = AtomicU64::new(0);
pub(crate) fn epoch() -> u64 {
    EPOCH.load(Ordering::SeqCst)
}
pub(super) fn changed(drain: bool) {
    EPOCH.store((epoch() | 1).wrapping_add(1) | u64::from(drain), Ordering::SeqCst);
}

pub(crate) fn armed_or_closing() -> bool {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.armed.is_some() || st.closing || st.firing
}

#[cfg(target_os = "linux")]
pub(crate) struct Peer {
    owner: u64,
    closed: Option<u64>,
    pipe: Option<std::sync::Weak<crate::endpoint::Stream>>,
}

#[cfg(target_os = "linux")]
impl Peer {
    pub fn new(owner: u64) -> Self {
        Self { owner, closed: None, pipe: None }
    }

    pub fn bind(&mut self, pipe: &std::sync::Arc<crate::endpoint::Stream>) {
        self.pipe = Some(std::sync::Arc::downgrade(pipe));
    }

    // Only the owner of this exact closing lease may cross the OS
    // consent boundary. A revoked pipe cannot reacquire it.
    fn commit_on(&self, st: &mut State, epoch: u64) -> bool {
        if self.closed != Some(epoch) || st.peer != Some(self.owner) || !st.closing {
            return false;
        }
        st.power_committed = true;
        true
    }

    pub fn commit_power(&self, epoch: u64) -> bool {
        self.commit_on(&mut state().lock().unwrap_or_else(|e| e.into_inner()), epoch)
    }

    pub fn commit_quit(&mut self, epoch: u64) -> bool {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if !self.acquire(&mut st, &crate::starts::POWER, epoch, true) {
            return false;
        }
        st.quitting = true;
        true
    }

    fn set(&mut self, epoch: u64, closing: bool) -> bool {
        self.acquire(&mut state().lock().unwrap_or_else(|e| e.into_inner()), &crate::starts::POWER, epoch, closing)
    }

    fn acquire(&mut self, st: &mut State, gate: &AtomicBool, epoch: u64, closing: bool) -> bool {
        if st.peer.is_some_and(|p| p != self.owner) || self.closed.is_some_and(|e| e != epoch || !closing || st.peer != Some(self.owner)) {
            return false;
        }
        st.peer = Some(self.owner);
        st.remote_drain = epoch & 1 == 1;
        if closing {
            self.closed = Some(epoch);
            st.closing_pipe.clone_from(&self.pipe);
            close(st, gate, true);
        }
        true
    }

    pub fn pulse(&mut self, epoch: u64, closing: bool) -> Option<Pulse> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if !self.set(epoch, closing) {
            return None;
        }
        let board = if closing { crate::activity::fresh() } else { crate::activity::summary() };
        let mut pulse = Pulse {
            incarnation: crate::ipc::incarnation(),
            epoch,
            closing,
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            stamp: board.stamp,
            active: board.busy as u32,
            waiting: board.waiting as u32,
            ..Default::default()
        };
        for s in board.sessions.iter().filter(|s| s.busy).take(NAMES) {
            let mut names = s.life.background.names.clone();
            names.extend(crate::background::running_processes(&s.id));
            pulse.holders.push(Holder {
                target: String::new(),
                name: bounded(&crate::agents::chat_name(&s.id).unwrap_or_else(|| s.id.clone())),
                reason: bounded(&s.why()),
                processes: names.iter().take(2).map(|s| bounded(s)).collect(),
                waiting: s.life.phase == crate::activity::Phase::Asking,
                ours: false,
            });
        }
        pulse.pending = crate::starts::pending() as u32
            + u32::from(crate::agents::places_pending(&board.sessions))
            + crate::pty::manager().removals_pending() as u32;
        pulse.admitted = state().lock().unwrap_or_else(|e| e.into_inner()).admitted as u32;
        if board.read_at?.elapsed() >= Duration::from_secs(15) || crate::activity::last_activity() > board.last_activity? {
            return None;
        }
        Some(pulse)
    }
}

#[cfg(target_os = "linux")]
impl Peer {
    fn release(&mut self, st: &mut State, gate: &AtomicBool) {
        if st.peer == Some(self.owner) {
            st.peer = None;
            st.closing_pipe = None;
            st.power_committed = false;
            st.remote_drain = false;
            if self.closed.is_some() {
                close(st, gate, false);
            }
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Peer {
    fn drop(&mut self) {
        self.release(&mut state().lock().unwrap_or_else(|e| e.into_inner()), &crate::starts::POWER);
    }
}

// Invalidating the owner and closing its socket are one decision with
// refusing the input. The reader cannot renew an invalidated lease or
// turn it into Quit. An already committed Quit owns its own start seal.
#[cfg(target_os = "linux")]
pub(super) fn cancel_for_input(st: &mut State, gate: &AtomicBool) -> bool {
    if !st.closing || st.peer.is_none() || st.quitting || st.power_committed {
        return false;
    }
    if let Some(pipe) = st.closing_pipe.take().and_then(|p| p.upgrade()) {
        pipe.shutdown();
    }
    st.peer = None;
    st.remote_drain = false;
    close(st, gate, false);
    true
}

/// A seeded drain covers automatic restoration until control takes over.
/// No coordinator connection means no indefinite lease.
#[cfg(target_os = "linux")]
pub(crate) fn seed_drain() {
    state().lock().unwrap_or_else(|e| e.into_inner()).remote_drain = true;
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(18));
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if st.peer.is_none() {
            st.remote_drain = false;
        }
    });
}

pub(crate) fn begin_quit() {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    changed(false);
    st.armed = None;
    st.countdown = None;
    close(&mut st, &crate::starts::POWER, true);
    drop(st);
    let _ = crate::starts::seal_for_exit(Duration::from_secs(2));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn working() -> Pulse {
        Pulse {
            number: 1,
            active: 1,
            waiting: 1,
            holders: vec![Holder {
                name: "Review".into(),
                processes: vec!["build".into()],
                waiting: true,
                reason: "Waiting for approval".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_owner_can_upgrade_drain_to_closure_and_release_it() {
        let mut state = State::default();
        let gate = AtomicBool::new(false);
        let mut first = Peer::new(u64::MAX);
        let mut second = Peer::new(u64::MAX - 1);
        assert!(first.acquire(&mut state, &gate, 3, false));
        assert!(state.remote_drain && !gate.load(Ordering::SeqCst));
        assert!(!second.acquire(&mut state, &gate, 4, false));
        assert!(first.acquire(&mut state, &gate, 3, true));
        assert!(gate.load(Ordering::SeqCst));
        assert!(!first.acquire(&mut state, &gate, 4, true));
        assert!(!first.acquire(&mut state, &gate, 3, false));
        second.release(&mut state, &gate);
        assert!(state.closing);
        first.release(&mut state, &gate);
        assert!(!state.remote_drain && !state.closing && !gate.load(Ordering::SeqCst));
        assert!(second.acquire(&mut state, &gate, 4, true));
        assert!(state.closing && !state.remote_drain);
        second.release(&mut state, &gate);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn committed_lease_refuses_input_without_revoking_the_wind_down_owner() {
        let mut st = State::default();
        let gate = AtomicBool::new(false);
        let mut peer = Peer::new(u64::MAX - 4);
        assert!(!peer.commit_on(&mut st, 4));
        assert!(peer.acquire(&mut st, &gate, 4, true));
        assert!(!peer.commit_on(&mut st, 6));
        assert!(peer.commit_on(&mut st, 4));
        assert!(!cancel_for_input(&mut st, &gate));
        assert!(st.power_committed && gate.load(Ordering::SeqCst));
        assert!(peer.acquire(&mut st, &gate, 4, true));
        peer.release(&mut st, &gate);
        assert!(!st.power_committed && !st.closing);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_input_revokes_the_owner_before_the_host_finishes_verification() {
        let mut st = State::default();
        let gate = AtomicBool::new(false);
        let mut peer = Peer::new(u64::MAX - 2);
        let (_listener, mut host, guest) = crate::endpoint::tests::pair();
        let guest = std::sync::Arc::new(guest);
        peer.bind(&guest);
        assert!(peer.acquire(&mut st, &gate, 3, true));
        assert!(cancel_for_input(&mut st, &gate));
        assert!(!gate.load(Ordering::SeqCst) && !st.closing);
        assert!(!peer.acquire(&mut st, &gate, 3, true));
        assert!(!peer.commit_on(&mut st, 3));
        host.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        assert_eq!(std::io::Read::read(&mut host, &mut [0u8]).unwrap(), 0);
        let mut quit = Peer::new(u64::MAX - 3);
        assert!(quit.acquire(&mut st, &gate, 4, true));
        st.quitting = true;
        assert!(!cancel_for_input(&mut st, &gate));
        assert!(gate.load(Ordering::SeqCst));
        quit.release(&mut st, &gate);
    }

    #[test]
    fn sums_targets_and_names_sessions_processes_and_in_flight_work() {
        let mut board = Summary::of(Vec::new(), std::time::Instant::now());
        board.busy = 1;
        let mut p = working();
        assert!(p.valid() && !p.quiet());
        p.add("one", &mut board);
        p.add("two", &mut board);
        assert_eq!((board.busy, board.waiting), (3, 2));
        assert_eq!(board.remote[1].line(), "two · Review — Waiting for approval (build)");
        for pending in [true, false] {
            p = Pulse { number: 2, pending: u32::from(pending), admitted: u32::from(!pending), ..Default::default() };
            assert!(p.valid() && !p.quiet());
            p.add("three", &mut board);
        }
        assert_eq!(board.busy, 5);
    }

    #[test]
    fn activity_names_are_bounded_and_only_the_host_names_the_target() {
        for unsafe_name in ["\u{061c}", "\u{200f}", "\u{202e}", "\n", &"x".repeat(MAX + 1)] {
            let mut p = working();
            p.holders[0].name = unsafe_name.into();
            assert!(!p.valid());
        }
        let mut p = working();
        p.holders[0].target = "This PC".into();
        assert!(!p.valid());
        p = working();
        p.holders[0].processes = vec!["proc".into(); 3];
        assert!(!p.valid());
        p = working();
        p.holders.clear();
        assert!(!p.valid());
        p = working();
        p.admitted = u32::MAX;
        assert!(!p.valid());
    }
}
