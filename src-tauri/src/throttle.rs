//! Per-account hold after a usage endpoint turns a request down: a growing
//! cool-off after a 429, and a fixed one after a 403, a refusal.
//!
//! Both providers' usage endpoints throttle an eager poller, and neither says
//! for how long (Anthropic sends retry-after 0). Observed behavior is that
//! coming back a few minutes later just earns the next 429, so a throttled
//! account sits out a full cool-off without a request; each 429 in a row
//! doubles the wait up to a cap, which is both gentler on the endpoint and
//! what turned hundreds of log lines a day into a handful. The UI keeps the
//! last real numbers meanwhile.
//!
//! A refusal is remembered, in memory, until the endpoint answers or the
//! account signs in anew: it is logged once, and a reading taken before it is
//! shown as old (`refusal_stands`). Its age is told by the monotonic clock,
//! so a wall clock set either way neither ends nor lengthens a hold.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const COOLOFF_MS: u64 = 15 * 60 * 1000;
const MAX_MS: u64 = 60 * 60 * 1000;
/// How long a refused account is not asked again. Nothing says how long a
/// refusal lasts, and the person's own Refresh asks at once.
const REFUSED_FOR: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy)]
struct Throttle {
    until_ms: u64,
    cool_ms: u64,
}

fn map() -> &'static Mutex<HashMap<String, Throttle>> {
    static MAP: OnceLock<Mutex<HashMap<String, Throttle>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn now_ms() -> u64 {
    #[cfg(test)]
    if let Some(now) = TEST_TIME.with(std::cell::Cell::get) {
        return now;
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
thread_local! {
    static TEST_TIME: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn at_time_for_test<T>(now: u64, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_TIME.with(|clock| clock.set(self.0));
        }
    }
    let _restore = Restore(TEST_TIME.with(|clock| clock.replace(Some(now))));
    run()
}

/// Seconds left of a hold on this key, if one is in force.
pub fn remaining(key: &str) -> Option<u64> {
    let t = *map().lock().unwrap().get(key)?;
    let now = now_ms();
    (now < t.until_ms).then(|| ((t.until_ms - now) / 1000).max(1))
}

/// An answer means the sentence is served; the next 429 starts over short.
fn clear(key: &str) {
    map().lock().unwrap().remove(key);
}

/// The credentials a request was made with: a hash of the access token, so
/// that a new sign-in is told from the one before, the same user's too. Held
/// in memory and never written out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Login([u8; 32]);

impl Login {
    pub fn of(access_token: &str) -> Self {
        Self(Sha256::digest(access_token.as_bytes()).into())
    }
}

struct Refusal {
    at: Instant,
    /// The one refused: a folder signed in anew is not held.
    login: Login,
}

fn refusals() -> &'static Mutex<HashMap<String, Refusal>> {
    static MAP: OnceLock<Mutex<HashMap<String, Refusal>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn instant() -> Instant {
    let now = Instant::now();
    #[cfg(test)]
    let now = now + LATER.with(std::cell::Cell::get);
    now
}

#[cfg(test)]
thread_local! {
    static LATER: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

/// `run` with the monotonic clock `by` further on.
#[cfg(test)]
pub(crate) fn later_for_test<T>(by: Duration, run: impl FnOnce() -> T) -> T {
    let before = LATER.with(|later| later.replace(by));
    let out = run();
    LATER.with(|later| later.set(before));
    out
}

/// How long ago `login` at `key` was last refused, with no answer since.
fn refused_since(key: &str, login: Login) -> Option<Duration> {
    refusals().lock().unwrap().get(key).filter(|r| r.login == login).map(|r| instant().saturating_duration_since(r.at))
}

/// The endpoint answered the request made with `login`. `in_use` reads the
/// credentials the folder holds now: an answer to a login since replaced says
/// nothing of the one there.
pub fn answered(key: &str, login: Login, in_use: impl FnOnce() -> Option<Login>) {
    let mut refused = refusals().lock().unwrap();
    if in_use() == Some(login) {
        refused.remove(key);
        clear(key);
    }
}

/// Records a 403 to the usage request made with `login` at `key`, `code` the
/// error the server named where Luna knows it. Logged once, until an answer
/// comes; nothing where the folder holds other credentials by now (`in_use`).
pub fn refused(tag: &str, key: &str, login: Login, code: Option<&str>, in_use: impl FnOnce() -> Option<Login>) {
    let mut refused = refusals().lock().unwrap();
    if in_use() != Some(login) {
        return;
    }
    let news = refused.insert(key.to_string(), Refusal { at: instant(), login }).is_none_or(|before| before.login != login);
    drop(refused);
    if news {
        let code = code.unwrap_or("no error code Luna knows");
        let minutes = REFUSED_FOR.as_secs() / 60;
        crate::log::warn(
            tag,
            &format!("usage refused for {key}: 403, {code}; not asked again for {minutes} min, nor logged until it answers"),
        );
    }
}

/// Whether a refusal holds the next request back.
pub fn refusal_holds(key: &str, login: Login) -> bool {
    refused_since(key, login).is_some_and(|ago| ago < REFUSED_FOR)
}

/// Whether a reading taken at `taken_ms` (None: there is none) is to be shown
/// as one usage was refused after: from a refusal until an answer, unless a
/// newer one came another way (the CLI's own) and is younger than
/// `current_ms`.
pub fn refusal_stands(key: &str, login: Login, taken_ms: Option<f64>, current_ms: u64) -> bool {
    refused_since(key, login).is_some_and(|ago| {
        !taken_ms.is_some_and(|taken| {
            let age = now_ms().saturating_sub(taken as u64);
            age < current_ms && u128::from(age) < ago.as_millis()
        })
    })
}

/// Records a 429. Honors a real retry-after if one ever appears, but never
/// comes back sooner than the cool-off. Returns the hold in seconds.
pub fn hit(tag: &str, key: &str, retry_after_secs: u64) -> u64 {
    let mut m = map().lock().unwrap();
    let previous = m.get(key).map(|t| t.cool_ms);
    let cool_ms = retry_after_secs.saturating_mul(1000).max(previous.map_or(COOLOFF_MS, |c| c.saturating_mul(2).min(MAX_MS)));
    m.insert(key.to_string(), Throttle { until_ms: now_ms().saturating_add(cool_ms), cool_ms });
    drop(m);
    // A single 429 is routine — the UI shows the hold and keeps the last
    // numbers — and logging each one was most of the log file. Only a second
    // one in a row says something, and only while the hold is still growing:
    // at the cap this repeats every hour for as long as the account is
    // throttled, and that is the flood the escalation exists to stop.
    if previous.is_some_and(|p| p != cool_ms) {
        crate::log::warn(
            tag,
            &format!(
                "429 for {key}{} — cooling off {}s",
                if retry_after_secs > 0 { format!(", retry-after {retry_after_secs}s") } else { String::new() },
                cool_ms / 1000
            ),
        );
    }
    cool_ms / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_holds_one_login_until_its_time_or_an_answer() {
        let key = "/throttle-test/refused";
        let (old, new) = (Login::of("token-1"), Login::of("token-2"));
        refused("limits", key, old, Some("permission_error"), || Some(old));
        later_for_test(REFUSED_FOR - Duration::from_secs(1), || {
            assert!(refusal_holds(key, old));
            assert!(!refusal_holds(key, new), "signed in anew, as the same user or another");
        });
        later_for_test(REFUSED_FOR, || {
            assert!(!refusal_holds(key, old), "asked again");
            assert!(refusal_stands(key, old, Some((now_ms() - 3_600_000) as f64), 60_000), "and old until answered");
        });
        answered(key, old, || Some(old));
        assert!(!refusal_holds(key, old) && !refusal_stands(key, old, None, 60_000));
    }

    /// The wall clock set either way moves neither end of a hold.
    #[test]
    fn a_hold_is_timed_by_the_monotonic_clock() {
        let key = "/throttle-test/clock";
        let login = Login::of("token");
        at_time_for_test(5_000_000_000, || refused("limits", key, login, None, || Some(login)));
        at_time_for_test(1_000_000_000, || {
            later_for_test(REFUSED_FOR, || assert!(!refusal_holds(key, login), "set back"));
        });
        at_time_for_test(9_000_000_000, || assert!(refusal_holds(key, login), "set forward"));
        answered(key, login, || Some(login));
    }

    #[test]
    fn an_older_logins_answer_changes_nothing_of_the_newer_ones() {
        let key = "/throttle-test/logins";
        let (old, new) = (Login::of("token-1"), Login::of("token-2"));
        refused("limits", key, new, None, || Some(new));
        // Its request was out while the folder signed in anew.
        refused("limits", key, old, None, || Some(new));
        assert!(refusal_holds(key, new), "not written over");
        answered(key, old, || Some(new));
        assert!(refusal_holds(key, new), "nor lifted");
        // And an older login refused late leaves none behind.
        answered(key, new, || Some(new));
        refused("limits", key, old, None, || Some(new));
        assert!(!refusal_holds(key, old) && !refusal_holds(key, new));
    }

    #[test]
    fn only_a_current_reading_taken_since_the_refusal_is_not_old() {
        let key = "/throttle-test/stands";
        let login = Login::of("token");
        let at = 1_000_000_000;
        refused("limits", key, login, None, || Some(login));
        later_for_test(Duration::from_secs(120), || {
            at_time_for_test(at + 120_000, || {
                assert!(refusal_stands(key, login, None, 60_000), "no reading");
                assert!(refusal_stands(key, login, Some((at - 1) as f64), 600_000), "taken before");
                assert!(refusal_stands(key, login, Some((at + 1_000) as f64), 60_000), "taken since, and old by now");
                assert!(!refusal_stands(key, login, Some((at + 100_000) as f64), 60_000), "a current one");
            });
        });
        answered(key, login, || Some(login));
    }
}
