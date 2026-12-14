//! The rule at each read of the records: the machine held while any session
//! is active and let go a minute after, or while a rule is armed, and an armed
//! rule's quiet window, countdown and firing, with the line that says what
//! holds it up.
//!
//! Every span here is on the monotonic clock (`Instant`): a wall clock set
//! forward shortens nothing. The window and the countdown both run from the
//! last activity of any kind (`Summary::last_activity`, activity/ `touch`),
//! which a turn or a call that came and went between two reads moves too; and
//! the firing itself waits on a fresh read taken at that moment (`confirm`).

use super::*;
use std::time::{Duration, Instant};

/// Whether a rule is held up: by an active session (`Life::active`, not known
/// included), or by an agent's call that may yet start one.
fn held_up(st: &State, summary: &Summary) -> bool {
    summary.busy > 0 || st.admitted > 0 || crate::agents::places_pending(&summary.sessions)
}

/// The last activity a board says, a board made before any read being no
/// quiet at all.
fn last_of(summary: &Summary, now: Instant) -> Instant {
    summary.last_activity.unwrap_or(now)
}

/// One line naming every session that is active, or "" when none is.
fn blockers(summary: &Summary) -> String {
    summary
        .sessions
        .iter()
        .filter(|s| s.busy)
        .map(|s| format!("{} {}", crate::agents::label(&s.id), s.why()))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Whether the blocked line is due: on a change after a minute's quiet, or
/// every ten minutes while nothing changes. Pure, for the test.
fn blocked_log_due(st: &mut State, why: &str, now: u64) -> bool {
    let since = now.saturating_sub(st.blocked_logged_ms);
    let due = (why != st.blocked_why && since >= BLOCKED_LOG_MIN_MS) || since >= BLOCKED_LOG_EVERY_MS || st.blocked_logged_ms == 0;
    if due {
        st.blocked_why = why.to_string();
        st.blocked_logged_ms = now;
    }
    due
}

/// What one step of the automaton asks the outside world to do.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Hold(bool),
    Countdown {
        quiet_for_s: u64,
    },
    Canceled,
    /// The countdown has run out with nothing seen since it began: a fresh
    /// read decides (`confirm`).
    Due,
    /// The clocks moved across the countdown (a suspend during a read, a
    /// clock set): canceled, and the window starts over.
    Moved,
    Fire(Action),
}

/// Whether an armed rule holds the machine awake now: from the arming until
/// it fires or is disarmed, whatever the sessions do and whether keep-awake is
/// on. Left to Windows' idle timer, a PC quiet for the window fell asleep
/// before the countdown came, and the rule never fired. A shutdown or restart
/// keeps it while it fires, through the OS's grace and the CLIs' closing, as
/// an idle PC past its sleep timeout sleeps the moment the hold goes. A sleep
/// or hibernate lets go as it fires; kept armed, it holds again after the wake.
pub(super) fn arm_holds(st: &State) -> bool {
    match st.fired.filter(|_| st.firing) {
        Some(Action::Sleep | Action::Hibernate) => false,
        Some(_) => true,
        None => st.armed.is_some() && !st.firing,
    }
}

/// Whether anything wants the hold now: an active session with keep-awake on,
/// or an armed rule.
fn hold_wanted(st: &State, keep_awake: bool, summary: &Summary) -> bool {
    (keep_awake && summary.busy > 0) || arm_holds(st)
}

/// The automaton proper: pure over the state, so it can be driven by a test.
/// `holding` is only assumed to change where an effect says so.
///
/// Keep-awake holds while any session is active, and a minute after; an armed
/// rule holds from its arming until it fires or is disarmed (`arm_holds`). The
/// countdown starts once no session is active and the last activity is a whole
/// quiet window back (and so is the arming); any activity after the countdown
/// began cancels it, and the window then runs from that activity.
pub(super) fn advance(st: &mut State, keep_awake: bool, summary: &Summary, now: Instant) -> Vec<Effect> {
    let mut out = Vec::new();
    let last = last_of(summary, now);

    // -- keep awake -----------------------------------------------------
    if hold_wanted(st, keep_awake, summary) {
        st.release_at = None;
        if !st.holding {
            out.push(Effect::Hold(true));
        }
    } else if st.holding {
        let at = *st.release_at.get_or_insert(now + Duration::from_millis(HOLD_LINGER_MS));
        if now >= at {
            st.release_at = None;
            out.push(Effect::Hold(false));
        }
    }

    // -- when done --------------------------------------------------------
    let Some(armed) = st.armed.clone() else { return out };
    if let Some(c) = st.countdown {
        if held_up(st, summary) || last > c.started {
            st.countdown = None;
            out.push(Effect::Canceled);
        } else if now >= c.ends && !st.firing {
            out.push(Effect::Due);
        }
    } else if !held_up(st, summary) {
        let window = Duration::from_secs(armed.quiet_s);
        let quiet_since = last.max(armed.armed_at);
        let quiet_for = now.saturating_duration_since(quiet_since);
        if quiet_for >= window {
            let wall = now_ms();
            st.countdown = Some(Countdown {
                started: now,
                ends: now + Duration::from_millis(COUNTDOWN_MS),
                started_wall_ms: wall,
                ends_wall_ms: wall + COUNTDOWN_MS,
            });
            out.push(Effect::Countdown { quiet_for_s: quiet_for.as_secs() });
        }
    }
    out
}

/// The hold let go at once as an armed rule ends, disarmed or firing a sleep
/// or hibernate, unless keep-awake still holds it for an active session: the
/// arm's hold does not linger, and a sleep it fires is not to find the request
/// still set.
fn arm_over(st: &mut State, keep_awake: bool, summary: &Summary) -> Option<Effect> {
    if !st.holding || hold_wanted(st, keep_awake, summary) {
        return None;
    }
    st.release_at = None;
    Some(Effect::Hold(false))
}

/// What a read that fires does to the hold, before the firing's thread
/// starts: what nothing wants any more is let go (`arm_over`), and a hold this
/// same read asked for (one that did not take before) is not set after all.
pub(super) fn before_firing(st: &mut State, keep_awake: bool, summary: &Summary, effects: &mut Vec<Effect>) {
    if hold_wanted(st, keep_awake, summary) {
        return;
    }
    effects.retain(|e| *e != Effect::Hold(true));
    if !effects.contains(&Effect::Hold(false)) {
        effects.extend(arm_over(st, keep_awake, summary));
    }
}

/// A disarm: the rule and any countdown dropped, and the hold let go at once
/// if the rule was all that wanted it. Says whether a rule was armed: with
/// none, keep-awake's linger is left to run.
pub(super) fn disarm(st: &mut State, keep_awake: bool, summary: &Summary) -> (bool, Option<Effect>) {
    let was = st.armed.take().is_some();
    st.countdown = None;
    (was, if was { arm_over(st, keep_awake, summary) } else { None })
}

/// A countdown that has run out, decided on a fresh read (`fresh`) and the
/// last activity as it stands this moment (`last`): it fires only with no
/// session active and nothing at all since the countdown began; else it is
/// canceled and the window starts over. The two clocks (`now`, `wall_ms`) are
/// read at this moment and checked against the countdown's start: the reads
/// before it were taken as a minute went by, so a span far past that or one
/// the wall clock disagrees with is a suspend or a clock step across a read,
/// and the quiet before it is not to be trusted (`Effect::Moved`).
pub(super) fn confirm(st: &mut State, fresh: &Summary, last: Instant, now: Instant, wall_ms: u64) -> Effect {
    let Some(c) = st.countdown.take() else { return Effect::Canceled };
    let Some(armed) = st.armed.clone() else { return Effect::Canceled };
    let mono = now.saturating_duration_since(c.started);
    let wall = wall_ms as i64 - c.started_wall_ms as i64;
    if crate::activity::span_moved(mono, Duration::from_millis(COUNTDOWN_MS), wall) {
        return Effect::Moved;
    }
    if held_up(st, fresh) || last > c.started || now < c.ends || st.firing {
        return Effect::Canceled;
    }
    st.firing = true;
    st.fired = Some(armed.action);
    // Its end is reached: what a wake brings is free to work.
    if let Some(a) = st.armed.as_mut() {
        a.drain = false;
    }
    // Sleep and hibernate keep the arm: the rule applies again after the
    // wake, over a fresh quiet window.
    if matches!(armed.action, Action::Shutdown | Action::Restart | Action::Log) {
        st.armed = None;
    }
    Effect::Fire(armed.action)
}

/// A countdown that has run out, decided behind a barrier: admission is closed
/// first (`closing`: agents' calls refused, helper turns and Luna's writes into
/// panes too), then a fresh read is taken (`fresh`, with the power lock let go,
/// as a read takes the activity, session and helper locks) and the stamp read
/// (`stamp`) under the lock again, after it. Whatever started before the gate
/// closed is on that read or moved the stamp; whatever comes after is refused,
/// or (a hook, a person's key) moves the stamp too. Fired, admission stays
/// closed until the firing is over; else it opens again and the window starts
/// over. Nothing is closed and the OS is not asked until this has decided. A
/// panic in the read leaves it open again (`Reopen`), as a panic after closing
/// would hold every agent out until a restart.
pub(super) fn barrier<'a>(
    mut st: MutexGuard<'a, State>,
    lock: &'a Mutex<State>,
    gate: &'a AtomicBool,
    fresh: impl FnOnce() -> Summary,
    stamp: impl FnOnce() -> Instant,
    clock: impl Fn() -> (Instant, u64),
) -> (MutexGuard<'a, State>, Summary, Effect) {
    close(&mut st, gate, true);
    drop(st);
    let mut reopen = Reopen { lock, gate, firing: false, armed: true };
    let board = fresh();
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    let last = stamp();
    let (now, wall) = clock();
    let decided = confirm(&mut st, &board, last, now, wall);
    if !matches!(decided, Effect::Fire(_)) {
        close(&mut st, gate, false);
    }
    reopen.armed = false;
    (st, board, decided)
}

/// Opens admission again when dropped, a panic's unwind included: held across
/// the barrier's read (`armed`) and over a firing (`firing`, which is then
/// over too).
struct Reopen<'a> {
    lock: &'a Mutex<State>,
    gate: &'a AtomicBool,
    firing: bool,
    armed: bool,
}

impl Drop for Reopen<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut st = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.firing {
            st.firing = false;
            st.fired = None;
        }
        close(&mut st, self.gate, false);
    }
}

/// What a firing's thread runs: `fire`, then, however it ends, the firing is
/// over: refused, taken back, a wake, a panic. Luna may start work again.
pub(super) fn fired_and_over(lock: &Mutex<State>, gate: &AtomicBool, fire: impl FnOnce()) {
    let _over = Reopen { lock, gate, firing: true, armed: true };
    fire();
}

/// The reader's call, once per read of the records (`summary`), with `fresh`
/// to take another read the moment a countdown runs out.
pub fn tick(summary: &Summary, fresh: impl FnOnce() -> Summary) {
    let now_wall = now_ms();
    let settings = crate::settings::get();
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    let action = st.armed.as_ref().map(|a| a.action);
    let mut effects = advance(&mut st, settings.keep_awake, summary, Instant::now());
    let mut board = summary.clone();
    if effects.contains(&Effect::Due) {
        let decided;
        (st, board, decided) =
            barrier(st, state(), &crate::starts::POWER, fresh, crate::activity::last_activity, || (Instant::now(), now_ms()));
        effects.retain(|e| *e != Effect::Due);
        if matches!(decided, Effect::Fire(_)) {
            before_firing(&mut st, settings.keep_awake, &board, &mut effects);
        }
        effects.push(decided);
    }
    let summary = &board;

    for effect in effects {
        match effect {
            Effect::Hold(true) => {
                set_hold(&mut st, true, now_wall);
                if st.holding {
                    if arm_holds(&st) && !(settings.keep_awake && summary.busy > 0) {
                        crate::log::info("power", ARM_HOLD_LINE);
                    } else {
                        crate::log::info("power", &format!("awake hold set: {}", blockers(summary)));
                    }
                }
            }
            Effect::Hold(false) => {
                set_hold(&mut st, false, now_wall);
                if !st.holding {
                    match st.fired.filter(|_| st.firing) {
                        Some(a) => crate::log::info("power", &format!("awake hold let go: {} firing", a.as_str())),
                        None => crate::log::info(
                            "power",
                            &format!("awake hold let go: nothing active for a minute; last held by {}", st.held_by),
                        ),
                    }
                }
            }
            Effect::Canceled => {
                crate::log::warn("power", &format!("countdown canceled, the quiet window starts over: {}", why_held(&st, summary)));
            }
            Effect::Moved => {
                crate::log::warn(
                    "power",
                    "the clocks moved across the countdown (a sleep or a clock change during a read); the quiet window starts over",
                );
                crate::activity::reset_idle();
            }
            Effect::Countdown { quiet_for_s } => {
                let a = action.unwrap_or(Action::Log);
                crate::log::warn("power", &format!("no session active for {quiet_for_s}s; {} in {}s", a.as_str(), COUNTDOWN_MS / 1000));
                notify(
                    &format!("Luna will {} the PC in a minute", verb(a)),
                    "No session has been active for the whole quiet window. Click the power chip in Luna to cancel.",
                );
            }
            Effect::Due => {}
            Effect::Fire(a) => {
                std::thread::spawn(move || fired_and_over(state(), &crate::starts::POWER, || fire(a)));
            }
        }
    }

    if st.holding {
        let why = if summary.busy > 0 {
            st.held_by = blockers(summary);
            Some(st.held_by.clone())
        } else {
            st.armed.as_ref().filter(|_| arm_holds(&st)).map(|a| format!("{} armed, nothing active", a.action.as_str()))
        };
        if let Some(why) = why.filter(|_| now_wall.saturating_sub(st.hold_logged_ms) >= HOLD_LOG_EVERY_MS) {
            st.hold_logged_ms = now_wall;
            let hours = now_wall.saturating_sub(st.held_since_ms) / (60 * 60_000);
            crate::log::info("power", &format!("awake hold kept for {hours} h: {why}"));
        }
    }

    // -- say why an armed rule is not firing --------------------------------
    if st.armed.is_some() && st.countdown.is_none() && !st.firing {
        if held_up(&st, summary) {
            // Changes are judged on who is active and how, not on the full
            // line, whose names of what runs may change at every read.
            let who =
                summary.sessions.iter().filter(|s| s.busy).map(|s| format!("{} {:?}", s.id, s.life.phase)).collect::<Vec<_>>().join(" | ");
            if blocked_log_due(&mut st, &who, now_wall) {
                crate::log::warn("power", &format!("armed, not firing: {}", why_held(&st, summary)));
            }
        } else if !st.blocked_why.is_empty() {
            crate::log::warn("power", "armed, nothing active; countdown when the quiet window is full");
            st.blocked_why.clear();
            st.blocked_logged_ms = 0;
        }
    }

    publish(&mut st, summary);
}

/// What the log says as an armed rule takes the hold, or finds it set.
pub(super) const ARM_HOLD_LINE: &str = "armed: holding the PC awake until it fires or is canceled";

/// Sets or clears the awake request, `holding` saying what came of it. Unit
/// tests leave the machine alone and take the request as done.
pub(super) fn set_hold(st: &mut State, on: bool, now_wall: u64) {
    let was = st.holding;
    st.holding = if cfg!(test) { on } else { os::hold(on) };
    if st.holding && !was {
        st.held_since_ms = now_wall;
        st.hold_logged_ms = now_wall;
    }
}

/// What holds a rule up, in a line for the log.
fn why_held(st: &State, summary: &Summary) -> String {
    Some(blockers(summary)).filter(|w| !w.is_empty()).unwrap_or_else(|| match st.admitted {
        0 => "activity since the countdown began".to_string(),
        n => format!("{n} agent call(s) that may yet start work"),
    })
}

/// The reader noticed the clocks move: a sleep just ended, or the clock was
/// set. The quiet window starts over (activity `reset_idle`), and so does any
/// countdown.
pub fn woke() {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(line) = wake(&mut st) {
        crate::log::warn("power", &line);
    }
    publish(&mut st, &crate::activity::summary());
}

/// What `woke` does to the rule, and the line it says: a countdown under way
/// is dropped, and an armed rule then waits a whole quiet window from the
/// wake, counted from the stamp `reset_idle` has just moved, as the time
/// asleep was no quiet anybody saw. Nothing fires on the wake itself.
pub(super) fn wake(st: &mut State) -> Option<String> {
    let dropped = st.countdown.take().is_some();
    let armed = st.armed.as_ref()?;
    let count = if dropped { "countdown dropped" } else { "no countdown was under way" };
    Some(format!(
        "woke, or the clock was set, while a {} is armed: {count}; the {}s quiet window starts over",
        armed.action.as_str(),
        armed.quiet_s
    ))
}

/// The sessions active now, and of those the ones held on a question or a
/// permission, by their chat names.
pub(super) fn active_names(summary: &Summary, caller: Option<&str>) -> (Vec<String>, Vec<String>) {
    let name = |id: &str| crate::agents::chat_name(id).unwrap_or_else(|| id.to_string());
    let active: Vec<&crate::activity::SessionLife> = summary
        .sessions
        .iter()
        .filter(|s| s.busy && (Some(s.id.as_str()) != caller || s.life.phase != crate::activity::Phase::Running || s.life.background.any()))
        .collect();
    let waiting = active.iter().filter(|s| s.life.phase == crate::activity::Phase::Asking).map(|s| name(&s.id)).collect();
    (active.iter().map(|s| name(&s.id)).collect(), waiting)
}

pub(super) fn plural(n: usize) -> String {
    if n == 1 {
        "1 session is".to_string()
    } else {
        format!("{n} sessions are")
    }
}

pub(super) fn verb(a: Action) -> &'static str {
    match a {
        Action::Shutdown => "shut down",
        Action::Restart => "restart",
        Action::Hibernate => "hibernate",
        Action::Sleep => "put to sleep",
        Action::Log => "log-only",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: u64 = 60_000 + COUNTDOWN_MS;

    #[test]
    fn an_unread_answer_allows_countdown_but_a_place_refusal_holds_it() {
        use crate::activity::{Life, Phase, SessionLife};
        use crate::agents::{
            forget, register,
            test_support::{
                claim_refusal_for_test, expire_refusal_for_test, notifier_tick_for_test, refusal_for_power_test,
                silent_answer_for_power_test,
            },
        };
        use crate::provider::Provider;
        let (chat, lead) = ("power-refusal-chat", "power-refusal-lead");
        register(chat, Provider::Claude, "C:/p", "C:/acc/one", None, true, serde_json::json!({}));
        register(lead, Provider::Claude, "C:/p", "C:/acc/one", Some(chat), true, serde_json::json!({"background": true}));
        silent_answer_for_power_test(chat, lead);
        let summary = Summary::of(vec![SessionLife::of(chat, Life { phase: Phase::Ended, ..Life::default() })], at(0));
        let now = at(1_000);
        let countdown =
            || advance(&mut armed(Action::Shutdown, 0), false, &summary, now).iter().any(|e| matches!(e, Effect::Countdown { .. }));
        let terminal = crate::pty::notice_terminal(chat, Provider::Codex, false);
        assert!(countdown(), "unread answers are not active");
        let (lock, gate, clock) = due();
        let mut claim = None;
        let fresh = || {
            refusal_for_power_test(lead);
            claim = Some(claim_refusal_for_test(chat));
            crate::pty::manager().set_draft(chat, 1);
            summary.clone()
        };
        let (state, _, result) = barrier(lock.lock().unwrap(), &lock, &gate, fresh, || at(0), || clock);
        assert_eq!(result, Effect::Canceled, "the notifier claimed the refusal but has not entered power admission");
        drop(state);
        crate::pty::manager().set_draft(chat, 0);
        drop(claim);
        assert!(!countdown(), "a live top chat can still take the refusal");
        notifier_tick_for_test(chat);
        assert!(terminal.input.try_iter().collect::<String>().contains("No place was left"));
        assert!(countdown(), "the notifier delivered it");
        refusal_for_power_test(lead);
        crate::pty::manager().set_draft(chat, 1);
        notifier_tick_for_test(chat);
        assert!(terminal.input.try_recv().is_err() && countdown(), "the draft holds the notice only");
        crate::pty::manager().set_draft(chat, 0);
        expire_refusal_for_test(chat);
        assert!(countdown(), "the hold has a deadline");
        drop(terminal);
        notifier_tick_for_test(chat);
        let terminal = crate::pty::notice_terminal(chat, Provider::Codex, false);
        assert!(countdown(), "a closed chat's refusal expired");
        notifier_tick_for_test(chat);
        assert!(terminal.input.try_recv().is_err());
        refusal_for_power_test(lead);
        forget(lead);
        assert!(countdown(), "the line has no chat to notify for this refusal");
        notifier_tick_for_test(chat);
        assert!(terminal.input.try_recv().is_err());
        forget(chat);
        crate::activity::forget(chat);
    }

    #[test]
    fn restart_fires_once_and_drops_the_arm_as_a_shutdown_does() {
        assert_eq!(Action::parse("restart"), Some(Action::Restart));
        let mut st = armed(Action::Restart, 60);
        assert_eq!(fired(&mut st), vec![Effect::Fire(Action::Restart)]);
        assert!(st.armed.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn gui_alone_releases_the_hold_and_allows_shutdown_but_a_server_still_blocks_both() {
        use crate::procs::testkit::{idler, job_of, suspended_gui, Kids};
        use crate::provider::Provider;
        for provider in [Provider::Claude, Provider::Codex] {
            let mut kids = Kids(vec![suspended_gui()]);
            let job = job_of(&kids.0[0]);
            let read = || Summary::of(vec![crate::activity::after_turn_for_test(provider, job.clone())], at(0));
            let gui = read();
            assert_eq!(gui.sessions[0].life.status(), "idle");
            assert_eq!(crate::procs::left_in(&job).unwrap().len(), 1, "raw job kept");
            let mut hold = State { holding: true, ..Default::default() };
            advance(&mut hold, true, &gui, at(0));
            assert_eq!(advance(&mut hold, true, &gui, at(HOLD_LINGER_MS)), [Effect::Hold(false)]);
            let mut st = armed(Action::Shutdown, 60);
            assert_eq!(advance(&mut st, true, &gui, at(60_000)), [Effect::Countdown { quiet_for_s: 60 }]);
            let end = at(60_000 + COUNTDOWN_MS);
            assert_eq!(advance(&mut st, true, &gui, end), [Effect::Due]);
            let (now, wall) = on_time(&st, end);
            assert_eq!(confirm(&mut st, &read(), at(0), now, wall), Effect::Fire(Action::Shutdown));

            kids.0.push(idler(30));
            assert!(crate::procs::join(&job, kids.0[1].id()));
            let server = read();
            assert_eq!(server.sessions[0].life.status(), "background");
            assert_eq!(advance(&mut State::default(), true, &server, at(0)), [Effect::Hold(true)]);
            assert!(advance(&mut armed(Action::Shutdown, 60), true, &server, end).is_empty());
        }
    }

    #[test]
    fn hold_follows_activity_with_a_linger() {
        let mut st = State::default();
        assert_eq!(advance(&mut st, true, &board(1, None), at(0)), vec![Effect::Hold(true)]);
        st.holding = true;
        // Held while active; a quiet read starts the linger, not the release.
        assert_eq!(advance(&mut st, true, &board(1, None), at(10_000)), vec![]);
        assert_eq!(advance(&mut st, true, &board(0, Some(20_000)), at(20_000)), vec![]);
        assert_eq!(advance(&mut st, true, &board(0, Some(20_000)), at(20_000 + HOLD_LINGER_MS - 1)), vec![]);
        assert_eq!(advance(&mut st, true, &board(0, Some(20_000)), at(20_000 + HOLD_LINGER_MS)), vec![Effect::Hold(false)]);
    }

    #[test]
    fn keep_awake_off_does_not_hold() {
        let mut st = State::default();
        assert_eq!(advance(&mut st, false, &board(3, None), at(0)), vec![]);
    }

    /// An armed rule holds the machine with nothing active, keep-awake on or
    /// off, through the whole quiet window: in 0.20.0 the hold went a minute
    /// after the last turn, Windows' idle timer slept the PC inside a 300 s
    /// window, and the shutdown never fired.
    #[test]
    fn an_armed_rule_holds_the_machine_until_it_fires() {
        for action in [Action::Shutdown, Action::Restart, Action::Hibernate, Action::Sleep] {
            for keep_awake in [true, false] {
                // A hold that did not take at the arming is asked for again.
                let mut st = armed(action, 300);
                st.holding = false;
                assert_eq!(advance(&mut st, keep_awake, &board(0, Some(0)), at(0)), vec![Effect::Hold(true)], "{action:?}");
                st.holding = true;
                // The session that was at work ends: no linger runs out.
                assert_eq!(advance(&mut st, keep_awake, &board(1, None), at(1_000)), vec![]);
                for ms in [2_000, 2_000 + HOLD_LINGER_MS, 120_000, 301_999] {
                    assert_eq!(advance(&mut st, keep_awake, &board(0, Some(2_000)), at(ms)), vec![], "{action:?} at {ms}");
                }
                assert_eq!(advance(&mut st, keep_awake, &board(0, Some(2_000)), at(302_000)), vec![Effect::Countdown { quiet_for_s: 300 }]);
                assert_eq!(advance(&mut st, keep_awake, &board(0, Some(2_000)), at(302_000 + COUNTDOWN_MS)), vec![Effect::Due]);
                assert!(st.release_at.is_none(), "{action:?}: no release on its way");
            }
        }
    }

    /// Disarmed, the arm's hold goes at once, unless keep-awake holds it for
    /// an active session; and nothing takes it again. A cancel with nothing
    /// armed leaves keep-awake's linger to run.
    #[test]
    fn a_cancel_lets_the_arms_hold_go() {
        for keep_awake in [true, false] {
            let mut st = armed(Action::Shutdown, 300);
            assert_eq!(disarm(&mut st, keep_awake, &board(0, Some(0))), (true, Some(Effect::Hold(false))));
            assert!(st.armed.is_none() && st.countdown.is_none());
            st.holding = false;
            assert_eq!(advance(&mut st, keep_awake, &board(0, Some(0)), at(10_000)), vec![]);
        }
        let mut st = armed(Action::Shutdown, 300);
        assert_eq!(disarm(&mut st, true, &board(1, None)), (true, None), "keep-awake still holds for the active session");
        let mut st = armed(Action::Shutdown, 300);
        assert_eq!(disarm(&mut st, false, &board(1, None)), (true, Some(Effect::Hold(false))));
        let mut st = State { holding: true, ..Default::default() };
        assert_eq!(advance(&mut st, true, &board(0, Some(0)), at(0)), vec![], "the linger starts");
        assert_eq!(disarm(&mut st, true, &board(0, Some(0))), (false, None), "nothing armed, nothing let go");
        assert_eq!(advance(&mut st, true, &board(0, Some(0)), at(HOLD_LINGER_MS)), vec![Effect::Hold(false)], "a minute on, as before");
    }

    /// Fired, a sleep or hibernate lets the hold go before the firing's
    /// thread starts, takes none while it fires and, kept armed, holds again
    /// once it is over (the wake). A shutdown or restart keeps it while it
    /// fires, through the OS's grace and the CLIs' closing, and lets go a
    /// minute after one refused or taken back is over.
    #[test]
    fn a_firing_lets_the_hold_go_as_its_action_needs() {
        for action in [Action::Shutdown, Action::Restart, Action::Hibernate, Action::Sleep] {
            let suspends = matches!(action, Action::Sleep | Action::Hibernate);
            let mut st = armed(action, 60);
            assert_eq!(fired(&mut st), vec![Effect::Fire(action)]);
            let mut effects = vec![];
            before_firing(&mut st, true, &board(0, Some(0)), &mut effects);
            assert_eq!(effects, if suspends { vec![Effect::Hold(false)] } else { vec![] }, "{action:?}");
            st.holding = !suspends;
            for ms in [130_000, 130_000 + HOLD_LINGER_MS, 220_000] {
                assert_eq!(advance(&mut st, true, &board(0, Some(ms)), at(ms)), vec![], "{action:?} at {ms}: nothing while it fires");
            }
            st.firing = false;
            st.fired = None;
            let over = board(0, Some(230_000));
            if suspends {
                assert_eq!(advance(&mut st, true, &over, at(230_000)), vec![Effect::Hold(true)], "{action:?}");
            } else {
                assert_eq!(advance(&mut st, true, &over, at(230_000)), vec![], "{action:?}");
                assert_eq!(advance(&mut st, true, &over, at(230_000 + HOLD_LINGER_MS)), vec![Effect::Hold(false)], "{action:?}");
            }
        }
    }

    /// A hold that did not take is asked for again at every read; on the read
    /// that fires a sleep or hibernate it is dropped, not set under the
    /// suspend. A shutdown or restart keeps asking.
    #[test]
    fn a_hold_asked_for_on_the_firing_read_is_not_set_under_a_sleep() {
        for action in [Action::Shutdown, Action::Restart, Action::Hibernate, Action::Sleep] {
            let mut st = armed(action, 60);
            st.holding = false;
            let quiet = board(0, Some(0));
            assert_eq!(advance(&mut st, true, &quiet, at(60_000)), vec![Effect::Hold(true), Effect::Countdown { quiet_for_s: 60 }]);
            let end = at(60_000 + COUNTDOWN_MS);
            let mut effects = advance(&mut st, true, &quiet, end);
            assert_eq!(effects, vec![Effect::Hold(true), Effect::Due]);
            effects.retain(|e| *e != Effect::Due);
            let (now, wall) = on_time(&st, end);
            assert_eq!(confirm(&mut st, &quiet, at(0), now, wall), Effect::Fire(action));
            before_firing(&mut st, true, &quiet, &mut effects);
            let suspends = matches!(action, Action::Sleep | Action::Hibernate);
            assert_eq!(effects, if suspends { vec![] } else { vec![Effect::Hold(true)] }, "{action:?}");
        }
    }

    /// The OS put the PC to sleep while a rule was armed (a lid, a button, a
    /// low battery: the hold does not stop those). On the wake the reader
    /// moves the stamp (`reset_idle`) and calls `woke`: a countdown under way
    /// is dropped, nothing fires, and the rule waits a whole quiet window from
    /// the wake. Without `woke`, the clocks' check behind the barrier is what
    /// keeps it from firing.
    #[test]
    fn a_wake_while_armed_starts_the_quiet_window_afresh() {
        const ASLEEP: u64 = 8 * 3_600_000;
        // Asleep inside the window, and inside the countdown.
        for slept_at in [100_000, 330_000] {
            let mut st = armed(Action::Shutdown, 300);
            advance(&mut st, false, &board(0, Some(0)), at(slept_at));
            assert_eq!(st.countdown.is_some(), slept_at > 300_000);
            let woke_at = slept_at + ASLEEP;
            let line = wake(&mut st).expect("armed: said");
            assert!(line.contains(if slept_at > 300_000 { "countdown dropped" } else { "no countdown" }), "{line}");
            assert!(line.contains("300s quiet window starts over"), "{line}");
            assert!(st.armed.is_some() && st.countdown.is_none());
            let woken = board(0, Some(woke_at));
            assert_eq!(advance(&mut st, false, &woken, at(woke_at)), vec![], "nothing fires on the wake");
            assert_eq!(advance(&mut st, false, &woken, at(woke_at + 299_999)), vec![]);
            assert_eq!(advance(&mut st, false, &woken, at(woke_at + 300_000)), vec![Effect::Countdown { quiet_for_s: 300 }]);
        }
        assert_eq!(wake(&mut State::default()), None, "nothing armed, nothing said");
        // A countdown due across the sleep that `woke` missed: the barrier's
        // check of both clocks starts the window over.
        let mut st = armed(Action::Shutdown, 300);
        advance(&mut st, false, &board(0, Some(0)), at(300_000));
        let late = at(300_000 + ASLEEP);
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), late), vec![Effect::Due]);
        let wall = st.countdown.unwrap().started_wall_ms + ASLEEP;
        assert_eq!(confirm(&mut st, &board(0, Some(0)), at(0), late, wall), Effect::Moved);
        assert!(st.armed.is_some() && !st.firing);
    }

    #[test]
    fn arm_quiet_countdown_due_fire() {
        let mut st = armed(Action::Shutdown, 120);
        // Active: nothing. Quiet but not for long enough: nothing.
        assert_eq!(advance(&mut st, false, &board(1, None), at(0)), vec![]);
        assert_eq!(advance(&mut st, false, &board(0, Some(1_000)), at(60_000)), vec![]);
        // Quiet for the window: the countdown starts.
        assert_eq!(advance(&mut st, false, &board(0, Some(1_000)), at(121_000)), vec![Effect::Countdown { quiet_for_s: 120 }]);
        // Not yet. Then due, and a fresh read with nothing since fires it.
        assert_eq!(advance(&mut st, false, &board(0, Some(1_000)), at(150_000)), vec![]);
        let end = at(121_000 + COUNTDOWN_MS);
        assert_eq!(advance(&mut st, false, &board(0, Some(1_000)), end), vec![Effect::Due]);
        let (now, wall) = on_time(&st, end);
        assert_eq!(confirm(&mut st, &board(0, Some(1_000)), at(1_000), now, wall), Effect::Fire(Action::Shutdown));
        assert!(st.armed.is_none());
        assert!(st.firing);
    }

    /// A turn that starts and ends inside the countdown, between two reads:
    /// no read saw it active, but it moved the last activity, which cancels.
    #[test]
    fn a_turn_inside_the_countdown_cancels_it() {
        let mut st = armed(Action::Shutdown, 60);
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(60_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
        assert_eq!(advance(&mut st, false, &board(0, Some(80_000)), at(85_000)), vec![Effect::Canceled]);
        assert!(st.armed.is_some() && st.countdown.is_none());
        // The window then runs from that turn, whole.
        assert_eq!(advance(&mut st, false, &board(0, Some(80_000)), at(139_999)), vec![]);
        assert_eq!(advance(&mut st, false, &board(0, Some(80_000)), at(140_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
    }

    /// The countdown runs out on a quiet read, but a hook came after that read
    /// (a prompt): the fresh read at the moment of firing, or the last
    /// activity as it stands then, cancels it.
    #[test]
    fn the_firing_waits_on_a_fresh_read() {
        let mut st = armed(Action::Shutdown, 60);
        advance(&mut st, false, &board(0, Some(0)), at(60_000));
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(END)), vec![Effect::Due]);
        let (now, wall) = on_time(&st, at(END));
        assert_eq!(confirm(&mut st, &board(1, None), at(0), now, wall), Effect::Canceled, "a session active on the fresh read");
        assert!(st.armed.is_some() && !st.firing);
        let mut st = armed(Action::Shutdown, 60);
        advance(&mut st, false, &board(0, Some(0)), at(60_000));
        advance(&mut st, false, &board(0, Some(0)), at(END));
        let (now, wall) = on_time(&st, at(END));
        assert_eq!(confirm(&mut st, &board(0, Some(0)), at(END - 10), now, wall), Effect::Canceled, "a hook since the countdown began");
    }

    /// A countdown run out on a quiet sample, decided behind the barrier.
    fn due() -> (Mutex<State>, AtomicBool, (Instant, u64)) {
        let mut st = armed(Action::Shutdown, 60);
        advance(&mut st, false, &board(0, Some(0)), at(60_000));
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(END)), vec![Effect::Due]);
        let clock = on_time(&st, at(END));
        (Mutex::new(st), AtomicBool::new(false), clock)
    }

    /// A hook that starts a turn after the sample the countdown ran out on
    /// moves the stamp, which is read after the fresh read and under the lock:
    /// nothing fires, and admission, closed for the decision, opens again.
    #[test]
    fn a_hook_after_the_sample_cancels_the_firing() {
        let (lock, gate, clock) = due();
        let hook = Mutex::new(at(0));
        let fresh = || {
            // Admission is closed before the read: an agent's call is refused.
            assert!(gate.load(std::sync::atomic::Ordering::SeqCst));
            let call = admission::tests::enter_for_test(&lock);
            assert!(call.unwrap_err().contains(SHUTTING_DOWN));
            // The hook comes now, after the sample and before the decision.
            *hook.lock().unwrap() = at(END + 5);
            board(0, Some(0))
        };
        let (st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, fresh, || *hook.lock().unwrap(), || clock);
        assert_eq!(decided, Effect::Canceled);
        assert!(st.armed.is_some() && st.countdown.is_none() && !st.firing && !st.closing);
        assert!(!gate.load(std::sync::atomic::Ordering::SeqCst), "open again");
    }

    /// The Enter a person presses after the fresh read found the rollout
    /// ended moves the stamp (pty/ `write_session`), read after that: the
    /// turn it starts is not shut down under.
    #[test]
    fn an_enter_after_the_rollout_read_cancels_the_firing() {
        let (lock, gate, clock) = due();
        let stamp = Mutex::new(at(0));
        let fresh = || {
            let rollout_ended = board(0, Some(0));
            *stamp.lock().unwrap() = at(END + 1);
            rollout_ended
        };
        let (_st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, fresh, || *stamp.lock().unwrap(), || clock);
        assert_eq!(decided, Effect::Canceled);
        // With nothing since, the same barrier fires and keeps admission closed.
        let (lock, gate, clock) = due();
        let (st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, || board(0, Some(0)), || at(0), || clock);
        assert_eq!(decided, Effect::Fire(Action::Shutdown));
        assert!(st.closing && gate.load(std::sync::atomic::Ordering::SeqCst), "closed until the firing is over");
    }

    /// An agent's call that comes and goes between two reads leaves nothing
    /// on any read but the last activity it moved: the window starts over.
    #[test]
    fn a_call_between_reads_restarts_the_window() {
        let mut st = armed(Action::Shutdown, 60);
        // Quiet since 0; a send came and went at 50 s (`touch` on its way in and out).
        assert_eq!(advance(&mut st, false, &board(0, Some(50_000)), at(70_000)), vec![], "not a whole window since the call");
        assert_eq!(advance(&mut st, false, &board(0, Some(50_000)), at(110_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
        // One in the countdown cancels it.
        assert_eq!(advance(&mut st, false, &board(0, Some(115_000)), at(120_000)), vec![Effect::Canceled]);
    }

    /// Only the monotonic clock counts: the deadline the window shows is fixed
    /// as the countdown starts, and the countdown runs out by the monotonic
    /// clock alone (a wall clock set forward is the reader's `clock_moved`,
    /// which starts the window over).
    #[test]
    fn a_wall_clock_jump_shortens_nothing() {
        let mut st = armed(Action::Shutdown, 60);
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(60_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
        let shown = st.countdown.unwrap().ends_wall_ms;
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(70_000)), vec![], "ten seconds on, whatever the wall says");
        assert_eq!(st.countdown.unwrap().ends_wall_ms, shown);
    }

    /// A session not known yet, or held on a question, is active: neither
    /// lets the rule count down.
    #[test]
    fn an_unknown_or_asking_session_blocks_the_rule() {
        use crate::activity::{Life, Phase, SessionLife};
        for phase in [Phase::Unknown, Phase::Asking, Phase::Running] {
            let mut st = armed(Action::Shutdown, 60);
            let b = Summary::of(vec![SessionLife::of("s", Life { phase, ..Default::default() })], at(0));
            assert_eq!(b.busy, 1, "{phase:?}");
            assert_eq!(advance(&mut st, false, &b, at(600_000)), vec![], "{phase:?}");
            assert_eq!(st.countdown, None);
        }
        // Ended on a usage limit, with nothing beside it: not active, the rule goes.
        let limited = Life { phase: Phase::Ended, outcome: Some(crate::activity::Outcome::UsageLimit), ..Default::default() };
        let b = Summary::of(vec![SessionLife::of("s", limited)], at(0));
        assert_eq!((b.busy, b.stalled), (0, 1));
        let mut st = armed(Action::Shutdown, 60);
        assert_eq!(advance(&mut st, false, &b, at(60_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
    }

    /// A board of sessions that have given no evidence yet — just started, a
    /// registry or rollout missing or unreadable, a job that will not list, a
    /// helper taken up after a core restart whose old job nobody saw out —
    /// keeps the PC awake and never lets a power-off count down, however long.
    #[test]
    fn missing_evidence_keeps_the_pc_awake_and_never_fires() {
        use crate::activity::{Background, Life, Phase, SessionLife};
        let mut lives = crate::activity::lives_without_evidence_for_test();
        let restored_helper =
            Life { phase: Phase::Ended, background: Background { unlisted: true, ..Default::default() }, ..Default::default() };
        lives.push(SessionLife::of("restored", restored_helper));
        for one in lives.iter().cloned().map(|s| vec![s]).chain([lives.clone()]) {
            let mut st = armed(Action::Shutdown, 60);
            st.holding = false;
            let b = Summary::of(one, at(0));
            assert!(b.busy > 0, "{:?}", b.sessions);
            assert_eq!(advance(&mut st, true, &b, at(0)), vec![Effect::Hold(true)]);
            st.holding = true;
            for hour in 1..=24 {
                let effects = advance(&mut st, true, &b, at(hour * 3_600_000));
                assert!(effects.is_empty(), "{effects:?}: nothing counts down, nothing lets the PC go");
            }
            assert!(st.countdown.is_none() && st.holding && !st.firing);
        }
    }

    /// A rule armed on a board quiet for long waits its whole window from the
    /// arming all the same.
    #[test]
    fn the_window_counts_from_the_arming_at_the_earliest() {
        let mut st = armed(Action::Shutdown, 60);
        st.armed.as_mut().unwrap().armed_at = at(1_000_000);
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(1_030_000)), vec![]);
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(1_060_000)), vec![Effect::Countdown { quiet_for_s: 60 }]);
    }

    /// A call an agent made that may start work holds the rule as a session does.
    #[test]
    fn a_call_let_in_holds_the_rule() {
        let mut st = armed(Action::Shutdown, 60);
        st.admitted = 1;
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(600_000)), vec![]);
        st.admitted = 0;
        assert_eq!(advance(&mut st, false, &board(0, Some(0)), at(600_000)), vec![Effect::Countdown { quiet_for_s: 600 }]);
    }

    #[test]
    fn sleep_keeps_the_arm_after_firing() {
        let mut st = armed(Action::Sleep, 60);
        assert_eq!(fired(&mut st), vec![Effect::Fire(Action::Sleep)]);
        assert!(st.armed.is_some());
    }

    #[test]
    fn blocked_line_goes_out_on_change_and_on_schedule() {
        let mut st = State::default();
        assert!(blocked_log_due(&mut st, "a mid-turn", 1_000));
        // Same reason, too soon: quiet.
        assert!(!blocked_log_due(&mut st, "a mid-turn", 1_000 + BLOCKED_LOG_MIN_MS));
        // A new reason within the minute waits; after it, goes out.
        assert!(!blocked_log_due(&mut st, "b printing", 1_000 + BLOCKED_LOG_MIN_MS - 1));
        assert!(blocked_log_due(&mut st, "b printing", 1_000 + BLOCKED_LOG_MIN_MS));
        // Nothing changes: the ten-minute heartbeat.
        let t = 1_000 + BLOCKED_LOG_MIN_MS;
        assert!(!blocked_log_due(&mut st, "b printing", t + BLOCKED_LOG_EVERY_MS - 1));
        assert!(blocked_log_due(&mut st, "b printing", t + BLOCKED_LOG_EVERY_MS));
    }

    #[test]
    fn a_firing_in_progress_does_not_fire_twice() {
        let mut st = armed(Action::Sleep, 60);
        st.countdown = Some(Countdown { started: at(0), ends: at(1), started_wall_ms: 0, ends_wall_ms: 0 });
        st.firing = true;
        assert_eq!(advance(&mut st, true, &board(0, Some(0)), at(100)), vec![]);
        assert_eq!(confirm(&mut st, &board(0, Some(0)), at(0), at(100), 100), Effect::Canceled);
    }

    /// A suspend during the fresh read (or the one before it) leaves the
    /// clocks far past the countdown's end: the monotonic clock counts through
    /// it on Windows, the wall clock jumps on a step. Neither fires; admission
    /// opens and the window starts over.
    #[test]
    fn a_suspend_or_clock_step_across_the_read_cancels_the_firing() {
        let (_, _, (_, wall)) = due();
        let ms = |n: u64| Duration::from_millis(n);
        let slept = (at(END) + ms(8 * 3_600_000), wall + 8 * 3_600_000);
        let stepped = (at(END), wall + 3_600_000);
        for clock in [slept, stepped] {
            let (lock, gate, _) = due();
            let (st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, || board(0, Some(0)), || at(0), || clock);
            assert_eq!(decided, Effect::Moved);
            assert!(st.armed.is_some() && st.countdown.is_none() && !st.firing && !st.closing, "armed, no count, open");
            assert!(!gate.load(std::sync::atomic::Ordering::SeqCst), "open again");
        }
        // The same read on time fires.
        let (lock, gate, clock) = due();
        let (_st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, || board(0, Some(0)), || at(0), || clock);
        assert_eq!(decided, Effect::Fire(Action::Shutdown));
    }

    /// A panic in the barrier's read leaves admission open, not closed for
    /// good; one in the firing too, the firing being over.
    #[test]
    fn a_panic_in_the_read_or_the_firing_leaves_admission_open() {
        let (lock, gate, clock) = due();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            barrier(lock.lock().unwrap(), &lock, &gate, || panic!("the read failed"), || at(0), || clock)
        }));
        assert!(panicked.is_err());
        assert!(!gate.load(std::sync::atomic::Ordering::SeqCst), "the gate is open");
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!st.closing && st.armed.is_some(), "and the rule is still armed");
        drop(st);
        // A firing that panics: closed by the barrier that fired, open and over after.
        let (lock, gate, clock) = due();
        let (st, _, decided) = barrier(lock.lock().unwrap(), &lock, &gate, || board(0, Some(0)), || at(0), || clock);
        assert_eq!(decided, Effect::Fire(Action::Shutdown));
        assert!(st.closing && st.firing && gate.load(std::sync::atomic::Ordering::SeqCst));
        drop(st);
        let panicked =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fired_and_over(&lock, &gate, || panic!("the firing failed"))));
        assert!(panicked.is_err());
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!st.closing && !st.firing && st.fired.is_none());
        assert!(!gate.load(std::sync::atomic::Ordering::SeqCst));
    }
}
