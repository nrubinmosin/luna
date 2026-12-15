//! What the machine does about the sessions: stays awake while they work,
//! and — when asked — shuts down, restarts, hibernates or sleeps once they are
//! all done.
//!
//! Both follow one rule, read off each session's lifecycle record (activity/
//! `Life::active`): a session is active while a turn runs or waits for an
//! answer, while it runs a shell, a cron or a subagent beside its turns, and
//! while its state is not known. Keep-awake is a Windows power request
//! (`powercfg /requests` lists it as Luna's) held while any session is active
//! and released a minute after the last one stops being so.
//!
//! Shutdown-when-done is armed for the run, not saved, and holds the same
//! request from its arming until it fires or is disarmed, whatever the
//! sessions do: else Windows' idle timer puts the PC to sleep inside the quiet
//! window and the rule never fires. Armed, it waits for a quiet window in
//! which no session is active from start to end — a session parked on a usage limit is not: its
//! turn is over and nothing moves before the reset — then counts down a minute
//! with a notification. Any activity in the window or the countdown cancels
//! the count, leaves the arm in place and starts the window over: better not
//! to shut down than to shut down under work. Sleep and hibernate leave the
//! sessions running and stay armed, so after a
//! wake the same rule applies again; shutdown and restart ask the OS first, with
//! a grace, and only on its yes wind Luna down as a core leaving does, each CLI
//! asked to quit; restart also asks Windows to start the window at the next
//! sign-in, once. A refusal closes nothing, and a shutdown taken back after the
//! sessions closed has the window start the chats over.
//!
//! A rule may drain: until it fires, agents start nothing new, so it converges
//! rather than wait on work that keeps making work. Only the tools are refused
//! (`admit`, from mcp.rs); nothing a person does goes through there. A call let in
//! before a drain counts as at work until it has ended (`Entered`), and the arming
//! waits for it (`settle`). What a CLI starts by itself, a native subagent or a
//! `/loop`, Luna has no say in.
//!
//! The test build and unit tests never touch the machine: see `dry`.
//!
//! This module holds the state of the rule and what the window is shown of
//! it. The rest is split by what it does:
//!
//! - `rule`: each tick: the hold, the quiet window, the countdown, the firing.
//! - `machine`: what is done to the machine and said of it — notifications,
//!   the firing itself, each OS's calls, and the guard that keeps tests off it.
//! - `admission`: the agents' calls a draining rule refuses or waits for.
//! - `commands`: the window's commands and `luna_power_set`'s.

use crate::activity::Summary;
use crate::throttle::now_ms;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};

mod admission;
mod commands;
mod machine;
mod targets;
pub(crate) use targets::*;
mod rule;
#[cfg(test)]
mod testkit;

// Every file of the module reaches the others' items through `use super::*`,
// and the rest of the crate keeps its `crate::power::X` paths.
pub use admission::*;
pub use commands::*;
pub use machine::*;
pub use rule::*;
#[cfg(test)]
use testkit::*;

/// How long after the last active read the awake hold is let go.
const HOLD_LINGER_MS: u64 = 60_000;
/// The warning before the action fires.
const COUNTDOWN_MS: u64 = 60_000;
/// While armed and held up, the log says by whom: at once when the reason
/// changes (but not more often than this), and at least this often regardless,
/// so a night that ends with the PC still on can be read back.
const BLOCKED_LOG_MIN_MS: u64 = 60_000;
const BLOCKED_LOG_EVERY_MS: u64 = 10 * 60_000;
/// While the awake hold stands, the log says this often what keeps it: a hold
/// set in the evening and still on in the morning said nothing more, and
/// nobody could tell why the PC had stayed up.
const HOLD_LOG_EVERY_MS: u64 = 60 * 60_000;
/// How long a drain being armed waits for calls already let in: past a
/// `luna_session_spawn`'s own timeout. Longer, the rule still does not fire ahead of them.
const SETTLE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);
/// RunOnce takes a command of no more than this many characters.
const RUN_ONCE_MAX: usize = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Shutdown,
    Restart,
    Hibernate,
    Sleep,
    /// Runs the whole automaton and only writes a log line at the end.
    Log,
}

impl Action {
    pub fn parse(s: &str) -> Option<Action> {
        match s {
            "shutdown" => Some(Action::Shutdown),
            "restart" => Some(Action::Restart),
            "hibernate" => Some(Action::Hibernate),
            "sleep" => Some(Action::Sleep),
            "log" => Some(Action::Log),
            _ => None,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Action::Shutdown => "shutdown",
            Action::Restart => "restart",
            Action::Hibernate => "hibernate",
            Action::Sleep => "sleep",
            Action::Log => "log",
        }
    }
}

#[derive(Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Armed {
    pub action: Action,
    pub quiet_s: u64,
    pub armed_at_ms: u64,
    /// The same moment on the monotonic clock: what the quiet window counts
    /// from at the earliest.
    #[serde(skip)]
    pub armed_at: std::time::Instant,
    /// Agents start nothing new until it fires or is disarmed.
    pub drain: bool,
}

/// A countdown under way, on the monotonic clock: begun at `started`, due at
/// `ends`. Any activity after `started` cancels it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Countdown {
    started: std::time::Instant,
    ends: std::time::Instant,
    /// `started` and `ends` as wall time when it began, the first for the
    /// firing's check that no sleep or clock step came between, the second
    /// for the window to show.
    started_wall_ms: u64,
    ends_wall_ms: u64,
}

/// What the UI draws: the chip, its tooltip, and the menu's current values.
#[derive(Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PowerState {
    pub keep_awake: bool,
    /// The awake request is in force right now.
    pub holding: bool,
    pub armed: Option<Armed>,
    pub countdown_ends_at_ms: Option<u64>,
    pub summary: Summary,
    /// Counts the states sent (`publish`), from 1 in each core run: the
    /// native window takes an answer or an event only if it is not older
    /// than the one it shows, so a late answer cannot put back a countdown
    /// that a newer state has canceled.
    pub revision: u64,
}

#[derive(Default)]
struct State {
    armed: Option<Armed>,
    countdown: Option<Countdown>,
    holding: bool,
    /// When the hold may be released, once nothing is active.
    release_at: Option<std::time::Instant>,
    /// Who held the machine at the last active read, for the line that says
    /// the hold was let go: Windows sleeps at that moment when nobody has
    /// touched the PC for longer than its sleep timeout.
    held_by: String,
    /// When the hold was set, and when the log last said what keeps it.
    held_since_ms: u64,
    hold_logged_ms: u64,
    /// The last state sent to the UI, to send only changes.
    last_sent: Option<PowerState>,
    /// The revision of `last_sent` (`PowerState::revision`).
    revision: u64,
    firing: bool,
    /// Admission is closed (`closed`): from a countdown's end, before the
    /// fresh read that decides it, until it is canceled or what it fired is
    /// over.
    closing: bool,
    /// What is firing: agents are refused until that is over, drain or not, as
    /// what they start now the action would only take down with it.
    fired: Option<Action>,
    /// Agents' calls under way that may start work (`Entered`).
    admitted: usize,
    #[cfg(target_os = "linux")]
    peer: Option<u64>,
    #[cfg(target_os = "linux")]
    closing_pipe: Option<std::sync::Weak<crate::endpoint::Stream>>,
    #[cfg(target_os = "linux")]
    quitting: bool,
    #[cfg(target_os = "linux")]
    power_committed: bool,
    remote_drain: bool,
    /// The last "armed, not firing" line and when it went out.
    blocked_why: String,
    blocked_logged_ms: u64,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

// What admission's refusals say: the gate they share (`crate::starts`).
use crate::starts::SHUTTING_DOWN;

/// Closes admission or opens it again, the flag and its lock-free copy together.
fn close(st: &mut State, gate: &AtomicBool, closing: bool) {
    let reopened = st.closing && !closing;
    st.closing = closing;
    gate.store(closing, std::sync::atomic::Ordering::SeqCst);
    // The helper turns it refused wait for this, unless an update keeps the
    // gate closed (`starts::reopened`).
    if reopened {
        crate::starts::reopened();
    }
}

fn snapshot(st: &State, summary: &Summary) -> PowerState {
    PowerState {
        keep_awake: crate::settings::get().keep_awake,
        holding: st.holding,
        armed: st.armed.clone(),
        countdown_ends_at_ms: st.countdown.map(|c| c.ends_wall_ms),
        summary: summary.clone(),
        revision: st.revision,
    }
}

pub fn current() -> PowerState {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    snapshot(&st, &combined(crate::activity::summary()))
}

fn publish(st: &mut State, summary: &Summary) {
    let mut now = snapshot(st, summary);
    // Keep heartbeat freshness out of window change detection.
    now.summary.read_at = None;
    now.summary.stamp = 0;
    if st.last_sent.as_ref() != Some(&now) {
        st.revision += 1;
        now.revision = st.revision;
        crate::emit::to_ui("power://state", now.clone());
        st.last_sent = Some(now);
    }
}

#[cfg(test)]
mod publish_tests {
    use super::*;
    use crate::activity::{Life, Phase, SessionLife};

    fn board(phase: Phase) -> Summary {
        Summary::of(vec![SessionLife::of("pub-1", Life { phase, ..Default::default() })], std::time::Instant::now())
    }

    /// What the window is sent follows the board: a session's record changing
    /// is a change sent.
    #[test]
    fn a_change_of_a_record_is_sent() {
        let mut st = State::default();
        let sent = |st: &State| st.last_sent.as_ref().map(|p| (p.summary.busy, p.summary.sessions[0].life.phase));
        publish(&mut st, &board(Phase::Running));
        assert_eq!(sent(&st), Some((1, Phase::Running)));
        publish(&mut st, &board(Phase::Ended));
        assert_eq!(sent(&st), Some((0, Phase::Ended)));
    }

    /// Each state sent carries a newer revision than the last, and an answer
    /// made after it carries its revision: the window drops what is older.
    #[test]
    fn each_state_sent_is_newer_than_the_last_and_answers_carry_it() {
        let mut st = State::default();
        let (running, ended) = (board(Phase::Running), board(Phase::Ended));
        publish(&mut st, &running);
        let first = st.last_sent.as_ref().map(|p| p.revision);
        publish(&mut st, &running);
        assert_eq!(st.last_sent.as_ref().map(|p| p.revision), first, "nothing new, no new revision");
        publish(&mut st, &ended);
        let second = st.last_sent.as_ref().map(|p| p.revision);
        assert!(second > first && first > Some(0), "{first:?} then {second:?}");
        assert_eq!(Some(snapshot(&st, &ended).revision), second);
    }
}
