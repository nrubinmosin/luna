//! The accounts' usage as the bar shows it: each account's windows (5 hours,
//! week, a model's week), folded from `account_limits` and `codex_limits` as
//! the page's accounts store folds them, how long until each resets, the
//! cadence the polling keeps (never faster than the page's), and how much of
//! each account fits in the room the bar has.

use super::dto::{ClaudeLimits, CodexLimits};
use crate::term::paste::Provider;
use std::time::Duration;

/// How long between one account's ask and the next in a round: fired
/// together, the requests reach the usage endpoint at once and the second
/// account lives 429'd (the page's own 2 to 4 seconds).
pub const GAP: Duration = Duration::from_millis(3000);
/// The wait between rounds when every account has numbers.
const HEALTHY_S: u64 = 60;
/// After any 429: the endpoint sends no retry-after, so sit it out.
const THROTTLED_S: u64 = 180;
/// The wait after an unhappy round, a rung more each time, the last one
/// kept: a fixed short retry turned one 429 into a loop that kept the
/// endpoint throttled for good.
const BACKOFF_S: [u64; 6] = [30, 60, 120, 300, 600, 900];

/// Where an account's numbers stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Not asked yet.
    Loading,
    Ready,
    /// Its token expired and could not be renewed just now: the numbers are
    /// the last known.
    Stale,
    /// The endpoint answered 429.
    Throttled,
    /// The ask failed.
    Error,
}

/// One window of an account: which, how full, when it resets.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: String,
    /// The bar's key for it: `5H`, `W`, or a limit's initial (`F`).
    pub short: String,
    /// 0 to 1.
    pub used: f64,
    /// ISO 8601, as the endpoint sent it.
    pub reset_at: Option<String>,
}

/// One account with its usage.
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub provider: Provider,
    pub name: String,
    pub path: String,
    pub plan: Option<String>,
    /// Last said by an answer; false too before any answer has come
    /// (`answered`), which is not signed out.
    pub signed_in: bool,
    /// An answer has come: a failed ask says nothing of signing in.
    pub answered: bool,
    pub have_usage: bool,
    pub windows: Vec<Window>,
    pub sync: Standing,
    /// The service refused to report usage (403) and has not answered since:
    /// the numbers, if any, are old, whatever came of the polls after (`sync`).
    pub refused: bool,
    /// When the numbers were taken, epoch ms, as the endpoint's answer says.
    pub fetched_at_ms: Option<f64>,
    /// Made while the window runs (or made again at its path): told to the
    /// core, which then keeps nothing of a reading held under its name.
    pub made: bool,
}

/// One answer, folded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Round {
    pub plan: Option<String>,
    pub signed_in: bool,
    pub have_usage: bool,
    pub stale: bool,
    pub rate_limited: Option<u64>,
    pub refused: bool,
    pub fetched_at_ms: Option<f64>,
    /// None when the answer had no usable numbers.
    pub windows: Option<Vec<Window>>,
}

/// The bar's key for a window: `5H`, `W`, or a limit's initial (`F` for
/// Fable); Codex names its extra limits `<name> · <window>`, which get the
/// initial and the window (`G5H`, `GW`).
fn short_of(label: &str) -> String {
    let (name, window) = label.split_once(" · ").unwrap_or((label, ""));
    let key = match window {
        "5 hours" => "5H",
        "week" => "W",
        _ => "",
    };
    format!("{}{key}", name.trim().chars().next().map_or('?', |c| c.to_ascii_uppercase()))
}

impl Round {
    /// An answer of `account_limits` or `codex_limits`, by the account's CLI;
    /// None where it is not one.
    pub fn read(provider: Provider, answer: serde_json::Value) -> Option<Round> {
        match provider {
            Provider::Claude => serde_json::from_value(answer).ok().map(Round::claude),
            Provider::Codex => serde_json::from_value(answer).ok().map(Round::codex),
        }
    }

    pub fn claude(l: ClaudeLimits) -> Round {
        // Only the windows the answer had: one the server did not send is not
        // a window at 0%.
        let mut windows = Vec::new();
        if let Some(used) = l.h5 {
            windows.push(Window { label: "5 hours".into(), short: "5H".into(), used, reset_at: l.reset_h5.clone() });
        }
        if let Some(used) = l.week {
            windows.push(Window { label: "week".into(), short: "W".into(), used, reset_at: l.reset_week.clone() });
        }
        for s in &l.scoped {
            windows.push(Window {
                label: format!("{} · week", s.label),
                short: short_of(&s.label),
                used: s.used,
                reset_at: s.resets_at.clone(),
            });
        }
        for o in &l.other {
            windows.push(Window { label: o.label.clone(), short: short_of(&o.label), used: o.used, reset_at: o.resets_at.clone() });
        }
        Round {
            plan: l.plan,
            signed_in: l.signed_in,
            have_usage: l.have_usage,
            stale: l.stale,
            rate_limited: l.rate_limited,
            refused: l.usage_refused,
            fetched_at_ms: l.fetched_at_ms,
            windows: l.have_usage.then_some(windows),
        }
    }

    pub fn codex(l: CodexLimits) -> Round {
        let windows = l
            .windows
            .iter()
            .map(|w| Window {
                label: w.label.clone(),
                short: match w.label.as_str() {
                    "5 hours" => "5H".into(),
                    "week" => "W".into(),
                    other => short_of(other),
                },
                used: w.used,
                reset_at: w.resets_at.clone(),
            })
            .collect();
        Round {
            plan: l.plan,
            signed_in: l.signed_in,
            have_usage: l.have_usage,
            stale: l.stale,
            rate_limited: l.rate_limited,
            refused: l.usage_refused,
            fetched_at_ms: l.fetched_at_ms,
            windows: l.have_usage.then_some(windows),
        }
    }
}

impl Usage {
    pub fn new(provider: Provider, name: String, path: String) -> Usage {
        Usage {
            provider,
            name,
            path,
            plan: None,
            signed_in: false,
            answered: false,
            have_usage: false,
            windows: Vec::new(),
            sync: Standing::Loading,
            refused: false,
            fetched_at_ms: None,
            made: false,
        }
    }

    /// An answer said the account is signed out: not one still loading, nor
    /// one whose every ask failed.
    pub fn signed_out(&self) -> bool {
        self.answered && !self.signed_in
    }

    /// Keep the fullest window. This also keeps the higher percentage when
    /// two windows share a reset, while retaining both readings for hover.
    pub fn meter_window(&self) -> Option<&Window> {
        if !self.signed_in || !self.have_usage {
            return None;
        }
        self.windows.iter().rev().max_by(|a, b| a.used.total_cmp(&b.used))
    }

    /// An answer taken in (`None`: the ask failed). Identity always applies:
    /// it comes off disk and is right even when the usage endpoint is not
    /// reachable. A round that brought no numbers keeps the last real ones
    /// rather than wipe the meters for a minute. True when anything shown
    /// changed: the time the numbers were taken is not shown, and a round
    /// that moves only that draws nothing. Numbers taken before the ones held
    /// (a slow Refresh that fell back on what it had cached, answered after a
    /// newer poll) are not taken, as the page's store did not take a round
    /// asked before a Refresh answered: only their identity is news.
    pub fn apply(&mut self, round: Option<Round>) -> bool {
        let before = self.clone();
        match round {
            None => self.sync = Standing::Error,
            Some(r)
                if self.have_usage
                    && r.windows.is_some()
                    && r.fetched_at_ms.zip(self.fetched_at_ms).is_some_and(|(at, held)| at < held) =>
            {
                self.plan = r.plan;
                self.signed_in = r.signed_in;
                // Refused: the numbers held are old too.
                self.refused |= r.refused;
            }
            Some(r) => {
                self.plan = r.plan;
                self.signed_in = r.signed_in;
                self.answered = true;
                self.refused = r.refused;
                let sync = if r.rate_limited.is_some() {
                    Some(Standing::Throttled)
                } else if r.stale {
                    Some(Standing::Stale)
                } else {
                    None
                };
                match r.windows {
                    Some(windows) => {
                        self.have_usage = true;
                        self.windows = windows;
                        self.fetched_at_ms = r.fetched_at_ms;
                        self.sync = sync.unwrap_or(Standing::Ready);
                    }
                    None => self.sync = sync.unwrap_or(Standing::Error),
                }
            }
        }
        Usage { fetched_at_ms: self.fetched_at_ms, ..before } != *self
    }

    /// No numbers to show and none on the way: what drives the retry cadence
    /// (an account on cached numbers is serviceable, and a refused one is
    /// held by the core: asking sooner or later is the same to it).
    pub fn unhappy(&self) -> bool {
        self.sync != Standing::Ready && !self.have_usage && !self.refused
    }

    /// What to say of an account whose usage was refused: in full, and as it
    /// fits a narrow place.
    pub fn refusal(&self) -> Option<(String, String)> {
        if !self.refused {
            return None;
        }
        let who = match self.provider {
            Provider::Claude => "Anthropic",
            Provider::Codex => "OpenAI",
        };
        let said = format!("{who} refused to report its usage (403).");
        let short = format!("{who} refused usage (403).");
        if !self.have_usage {
            return Some((said, short));
        }
        let read = self.fetched_at_ms.and_then(crate::panels::millis).and_then(crate::panels::local_time);
        let read = read.map(|at| format!(", read {at}")).unwrap_or_default();
        Some((format!("{said} The figures are old{read}."), short))
    }
}

/// How long to wait before the next round, as the page's accounts store
/// does: a minute when every account has numbers, a rung of `BACKOFF_S` more
/// each unhappy round, never less than the endpoint's own word nor, after a
/// 429, three minutes.
#[derive(Debug, Default)]
pub struct Cadence {
    step: usize,
}

impl Cadence {
    /// `server_wait` is a core's word and goes to a timer, which adds it to the
    /// clock: no longer than a day of it is taken.
    pub fn next(&mut self, accounts: &[Usage], server_wait: u64) -> Duration {
        let server_wait = server_wait.min(86_400);
        let unhappy = accounts.iter().any(Usage::unhappy);
        let throttled = if accounts.iter().any(|a| a.sync == Standing::Throttled) { THROTTLED_S } else { 0 };
        let base = if unhappy {
            let rung = BACKOFF_S[self.step.min(BACKOFF_S.len() - 1)];
            self.step += 1;
            rung
        } else {
            self.step = 0;
            HEALTHY_S
        };
        Duration::from_secs(base.max(server_wait).max(throttled))
    }
}

// ------------------------------------------------------------------- time

/// The civil date of a day count from 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Epoch milliseconds as an ISO 8601 instant in UTC, to the second.
pub fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// An RFC 3339 instant (`2026-08-17T21:00:00+00:00`, a `Z`, a fraction of a
/// second) as epoch milliseconds, read as the panels read it; None for
/// anything else, a date there is none of among them.
pub fn parse_instant(s: &str) -> Option<i64> {
    crate::panels::text_instant(s).map(jiff::Timestamp::as_millisecond)
}

/// The time to reset, rounded down in one unit. A dash for no known reset.
pub fn fmt_reset(iso: Option<&str>, now_ms: u64) -> String {
    let Some(at) = iso.and_then(parse_instant) else { return "—".into() };
    let ms = at - now_ms as i64;
    if ms <= 0 {
        return "now".into();
    }
    let m = ms / 60_000;
    match m {
        0..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

/// The reset's two largest units and the time on the local clock.
pub fn reset_detail(iso: &str, now_ms: u64) -> Option<String> {
    let at = parse_instant(iso)?;
    let when = crate::panels::instant(at)?;
    let clock = crate::panels::on_clock(when, &crate::panels::zone_at(when)?, "%a %H:%M")?;
    let ms = at - now_ms as i64;
    if ms <= 0 {
        return Some(format!("resets now ({clock})"));
    }
    let minutes = ms / 60_000;
    let span = match minutes {
        0..60 => format!("{minutes}m"),
        60..1440 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d {}h", minutes / 1440, minutes / 60 % 24),
    };
    Some(format!("resets in {span} ({clock})"))
}

/// The integer percentage used by the bar's label, meter and color bands.
pub fn percent(w: &Window) -> i64 {
    // Multiplying a reported whole percentage back from a fraction can
    // land one float below it, as with 29 / 100.
    (w.used * 100.).next_up().floor() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(iso: &str) -> u64 {
        parse_instant(iso).unwrap() as u64
    }

    #[test]
    fn a_fractional_percentage_stays_below_the_next_whole_number() {
        let value = |used| percent(&Window { label: "week".into(), short: "W".into(), used, reset_at: None });
        assert_eq!((value(0.004), value(0.29), value(0.899), value(0.995), value(1.)), (0, 29, 89, 99, 100));
    }

    #[test]
    fn instants_parse_as_iso_and_rfc_3339() {
        assert_eq!(parse_instant("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_instant("2026-08-17T21:00:00+00:00"), Some(1_787_000_400_000));
        // A zone moves it, a fraction of a second is kept to the millisecond.
        assert_eq!(parse_instant("2026-08-17T23:00:00+02:00"), parse_instant("2026-08-17T21:00:00Z"));
        assert_eq!(parse_instant("2026-08-17T21:00:00.25Z"), Some(1_787_000_400_250));
        assert_eq!(parse_instant("2024-02-29T00:00:00Z"), Some(1_709_164_800_000), "a leap day");
        // And back.
        for ms in [0, 1_709_164_800_000, 1_787_000_400_000, 4_102_444_799_000] {
            assert_eq!(parse_instant(&iso(ms)), Some(ms), "{}", iso(ms));
        }
        assert_eq!(iso(1_787_000_400_999), "2026-08-17T21:00:00Z");
        for bad in ["", "tomorrow", "2026-13-01T00:00:00Z", "2026-08-17", "2026-08-17T25:00:00Z", "2026-08-17T21:00:00+x"] {
            assert_eq!(parse_instant(bad), None, "{bad}");
        }
        // A date there is none of shows no reset, in the bar or on hover.
        for bad in ["2026-02-31T12:00:00Z", "2026-02-29T00:00:00Z", "2026-04-31T00:00:00Z"] {
            assert_eq!((parse_instant(bad), fmt_reset(Some(bad), 0), reset_detail(bad, 0)), (None, "—".into(), None), "{bad}");
        }
    }

    #[test]
    fn a_reset_rounds_down_in_one_unit() {
        let now = at("2026-08-17T12:00:00Z");
        let say = |iso: &str| fmt_reset(Some(iso), now);
        assert_eq!(say("2026-08-17T12:42:00Z"), "42m");
        assert_eq!(say("2026-08-17T12:59:59Z"), "59m");
        assert_eq!(say("2026-08-17T15:05:00Z"), "3h");
        assert_eq!(say("2026-08-17T15:00:00Z"), "3h");
        assert_eq!(say("2026-08-21T12:00:00Z"), "4d");
        assert_eq!(say("2026-08-18T11:59:59Z"), "23h");
        assert_eq!(say("2026-08-18T12:00:00Z"), "1d");
        assert_eq!(say("2026-08-19T11:59:59Z"), "1d");
        assert_eq!(say("2026-08-17T11:00:00Z"), "now");
        assert_eq!(fmt_reset(None, now), "—");
        assert_eq!(fmt_reset(Some("soon"), now), "—");
    }

    #[test]
    fn reset_hover_shows_two_units_and_the_local_clock() {
        let reset = "2026-08-18T17:20:00Z";
        let when = jiff::Timestamp::from_millisecond(at(reset) as i64).unwrap();
        let clock = when.to_zoned_datetime(crate::panels::zone_at(when).unwrap());
        let clock = clock.strftime("%a %H:%M");
        assert_eq!(reset_detail(reset, at("2026-08-18T09:26:00Z")), Some(format!("resets in 7h 54m ({clock})")));
        assert_eq!(reset_detail(reset, at("2026-08-17T09:26:00Z")), Some(format!("resets in 1d 7h ({clock})")));
        assert_eq!(reset_detail(reset, at(reset)), Some(format!("resets now ({clock})")));
        assert_eq!(reset_detail("soon", at(reset)), None);
    }

    fn claude(h5: Option<f64>, have: bool) -> ClaudeLimits {
        ClaudeLimits {
            signed_in: true,
            plan: Some("Max".into()),
            have_usage: have,
            h5,
            week: Some(0.2),
            reset_h5: Some("2026-08-17T15:00:00Z".into()),
            scoped: vec![super::super::dto::ExtraLimit { label: "Fable".into(), used: 0.4, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn claudes_answer_folds_into_its_windows() {
        let r = Round::claude(claude(Some(0.5), true));
        let keys: Vec<_> = r.windows.as_ref().unwrap().iter().map(|w| w.short.as_str()).collect();
        assert_eq!(keys, ["5H", "W", "F"]);
        // A window the answer lacks is absent, not at 0%.
        let r = Round::claude(claude(None, true));
        let keys: Vec<_> = r.windows.as_ref().unwrap().iter().map(|w| w.short.as_str()).collect();
        assert_eq!(keys, ["W", "F"]);
        assert_eq!(Round::claude(claude(Some(0.5), false)).windows, None);
        assert_eq!(short_of("Codex Spark · 5 hours"), "C5H");
        assert_eq!(short_of("g · week"), "GW");
        assert_eq!(short_of(""), "?");
    }

    #[test]
    fn a_round_with_no_numbers_keeps_the_last_real_ones() {
        let mut a = Usage::new(Provider::Claude, "work".into(), "p".into());
        assert!(a.unhappy(), "not asked yet");
        assert!(a.apply(Some(Round::claude(claude(Some(0.5), true)))));
        assert_eq!((a.sync, a.have_usage, a.windows.len(), a.unhappy()), (Standing::Ready, true, 3, false));
        // Throttled with nothing new: the meters stay, only the state moves.
        let throttled = Round { rate_limited: Some(60), signed_in: true, ..Default::default() };
        assert!(a.apply(Some(throttled)));
        assert_eq!((a.sync, a.windows.len()), (Standing::Throttled, 3));
        assert!(!a.unhappy(), "on kept numbers it is serviceable");
        // The same answer twice changes nothing shown.
        assert!(a.apply(None));
        assert_eq!((a.sync, a.windows.len()), (Standing::Error, 3));
        assert!(!a.apply(None));
        // The same numbers taken again later: nothing shown moved.
        let mut again = claude(Some(0.5), true);
        again.fetched_at_ms = Some(1.0);
        assert!(a.apply(Some(Round::claude(again.clone()))), "back from the error");
        again.fetched_at_ms = Some(60_001.0);
        assert!(!a.apply(Some(Round::claude(again))));
        assert_eq!(a.fetched_at_ms, Some(60_001.0), "kept, for the agents' account list");
    }

    /// An answer whose numbers were taken before the ones held does not put
    /// them back; its identity still comes in.
    #[test]
    fn an_older_round_does_not_replace_newer_numbers() {
        let mut a = Usage::new(Provider::Claude, "work".into(), "p".into());
        let mut newer = claude(Some(0.5), true);
        newer.fetched_at_ms = Some(2_000.0);
        assert!(a.apply(Some(Round::claude(newer))));
        let mut older = claude(Some(0.1), true);
        older.fetched_at_ms = Some(1_000.0);
        older.plan = Some("Pro".into());
        assert!(a.apply(Some(Round::claude(older))), "the plan moved");
        assert_eq!((a.windows[0].used, a.fetched_at_ms, a.plan.as_deref()), (0.5, Some(2_000.0), Some("Pro")));
        assert_eq!(a.sync, Standing::Ready);
        // One taken later is taken.
        let mut later = claude(Some(0.7), true);
        later.fetched_at_ms = Some(3_000.0);
        assert!(a.apply(Some(Round::claude(later))));
        assert_eq!((a.windows[0].used, a.fetched_at_ms), (0.7, Some(3_000.0)));
    }

    /// Refused, the kept numbers stay and are said to be old, until an answer
    /// that is not.
    #[test]
    fn a_refused_account_says_its_numbers_are_old() {
        let mut a = Usage::new(Provider::Claude, "work".into(), "p".into());
        let mut held = claude(Some(0.5), true);
        held.fetched_at_ms = Some(2_000.0);
        a.apply(Some(Round::claude(held.clone())));
        assert_eq!(a.refusal(), None);
        let refused = ClaudeLimits { usage_refused: true, ..held.clone() };
        assert!(a.apply(Some(Round::claude(refused.clone()))));
        assert_eq!((a.refused, a.windows.len(), a.unhappy()), (true, 3, false));
        assert!(a.refusal().unwrap().0.starts_with("Anthropic refused to report its usage (403). The figures are old, read "));
        // Neither a 429 nor a failed poll after it takes the mark away.
        a.apply(Some(Round { signed_in: true, rate_limited: Some(60), refused: true, ..Default::default() }));
        assert_eq!((a.sync, a.refused), (Standing::Throttled, true));
        a.apply(None);
        assert_eq!((a.sync, a.refused), (Standing::Error, true));
        assert!(a.refusal().is_some());
        // Numbers older than those held are not taken; the refusal is.
        a.apply(Some(Round::claude(held.clone())));
        assert_eq!((a.sync, a.refused), (Standing::Ready, false));
        a.apply(Some(Round::claude(ClaudeLimits { fetched_at_ms: Some(1_000.0), ..refused })));
        assert_eq!((a.refused, a.fetched_at_ms), (true, Some(2_000.0)));
        // Nothing to show: said so, and no reason to hurry back.
        let mut none = Usage::new(Provider::Codex, "home".into(), "q".into());
        none.apply(Some(Round { signed_in: true, refused: true, ..Default::default() }));
        assert_eq!((none.refused, none.unhappy()), (true, false));
        assert_eq!(none.refusal().unwrap().0, "OpenAI refused to report its usage (403).");
    }

    #[test]
    fn the_cadence_is_never_faster_than_the_pages() {
        let mut ready = Usage::new(Provider::Claude, "a".into(), "p".into());
        ready.apply(Some(Round::claude(claude(Some(0.1), true))));
        let lost = Usage::new(Provider::Codex, "b".into(), "q".into());
        let mut c = Cadence::default();
        let secs = |d: Duration| d.as_secs();
        assert_eq!(secs(c.next(std::slice::from_ref(&ready), 0)), 60);
        // Unhappy rounds climb the ladder to its last rung and stay there.
        let all = [ready.clone(), lost];
        let ladder: Vec<u64> = (0..8).map(|_| secs(c.next(&all, 0))).collect();
        assert_eq!(ladder, [30, 60, 120, 300, 600, 900, 900, 900]);
        // A happy round starts it over; the server's word and a 429 stretch it.
        assert_eq!(secs(c.next(std::slice::from_ref(&ready), 0)), 60);
        assert_eq!(secs(c.next(std::slice::from_ref(&ready), 400)), 400);
        ready.apply(Some(Round { rate_limited: Some(1), signed_in: true, ..Default::default() }));
        assert_eq!(secs(c.next(std::slice::from_ref(&ready), 0)), 180);
        assert_eq!(secs(c.next(std::slice::from_ref(&ready), u64::MAX)), 86_400);
    }

    /// Signed out only where an answer said so: not before one, not after
    /// every ask failed; an ask failing later keeps what the last answer said.
    #[test]
    fn signed_out_is_what_an_answer_said() {
        let mut a = Usage::new(Provider::Codex, "personal".into(), "p".into());
        assert!(!a.signed_out(), "loading");
        a.apply(None);
        assert!(!a.signed_out(), "the ask failed: nothing said");
        a.apply(Some(Round { signed_in: false, ..Default::default() }));
        assert!(a.signed_out());
        a.apply(None);
        assert!(a.signed_out(), "the last answer's word");
        a.apply(Some(Round { signed_in: true, ..Default::default() }));
        assert!(!a.signed_out());
    }

    #[test]
    fn the_meter_uses_the_fullest_window_and_keeps_all_windows_for_hover() {
        let mut a = Usage::new(Provider::Claude, "work".into(), "p".into());
        let mut round = claude(Some(0.3), true);
        round.reset_week = Some("2026-08-21T12:00:00Z".into());
        round.scoped[0].resets_at = round.reset_week.clone();
        a.apply(Some(Round::claude(round)));
        assert_eq!(a.meter_window().unwrap().label, "Fable · week");
        assert_eq!(a.windows.len(), 3);
        a.windows[0].used = 0.8;
        assert_eq!(a.meter_window().unwrap().label, "5 hours");
        a.signed_in = false;
        assert!(a.meter_window().is_none());
    }

    #[test]
    fn codex_uses_only_the_windows_the_provider_reported() {
        let round = Round::read(
            Provider::Codex,
            serde_json::json!({
                "signedIn": true, "haveUsage": true,
                "windows": [{ "label": "week", "used": 0.78 }]
            }),
        )
        .unwrap();
        let mut a = Usage::new(Provider::Codex, "work".into(), "p".into());
        a.apply(Some(round));
        assert_eq!(a.windows.len(), 1);
        assert_eq!(a.meter_window().unwrap().label, "week");
    }
}
