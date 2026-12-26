//! How an account stands, in words: the sentence on its page, its line in the
//! list, and the button that state calls for. Worked out together from what is
//! read of it, so the three never part.

use super::place::LimitsState;
use super::{Account, Limits, UsageWindow};
use crate::panels::Provider;

/// Shares of a limit, in percent: from here it is close, and from here on it
/// is nearly gone.
pub(super) const CLOSE: i32 = 70;
pub(super) const NEARLY_GONE: i32 = 90;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Standing {
    /// What the sentence says before and after the account's name.
    pub say: (String, String),
    /// Its second line in the list.
    pub line: String,
    /// Something is to be done: the list marks it.
    pub marked: bool,
    /// How full its fullest limit is, 0 to 1, where that is known.
    pub used: Option<f32>,
    /// The main button's words, and what it leads to.
    pub main: Option<(&'static str, String)>,
}

/// Who an account is with.
pub(super) fn company(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Anthropic",
        Provider::Codex => "OpenAI",
    }
}

/// In whole percent; all of it only where all of it is used.
pub(super) fn percent(used: f32) -> i32 {
    let percent = (used * 100.).round() as i32;
    if used < 1. { percent.min(99) } else { percent }
}

/// The name of a limit in a sentence: "5-hour limit", "weekly limit for Fable".
fn limit(w: &UsageWindow) -> String {
    if let Some(only) = &w.only {
        return format!("weekly limit for {only}");
    }
    let label = w.label.as_str();
    if matches!(label, "Weekly" | "week") {
        return "weekly limit".into();
    }
    let span = label.split_once(' ').filter(|(n, unit)| n.parse::<u32>().is_ok() && !unit.contains(' '));
    match span {
        Some((n, unit)) => format!("{n}-{} limit", unit.trim_end_matches('s')),
        None if label.ends_with("limit") => label.into(),
        None => format!("{label} limit"),
    }
}

/// A moment in a sentence: "at 15:00" today, else "on Tue 24 Nov at 09:00".
fn when(at: Option<&str>) -> Option<String> {
    let at = crate::panels::text_instant(at?)?;
    crate::panels::wall(at, crate::panels::zone_at, ["at %H:%M", "on %a %-d %b at %H:%M"])
}

/// Whose the settings of an account are: `from`, the account the others of
/// its CLI copy, whether that one is gone, and whether at every start.
pub(super) fn copied(a: &Account, from: Option<(&str, bool)>, every: bool) -> String {
    let cli = a.provider.label();
    let source = |from: &str| format!("{}/{from}", a.provider.key());
    match from {
        None => "Its own, shared with no other account.".into(),
        Some((from, _)) if from == a.name && every => format!("The other {cli} accounts copy it at every start."),
        Some((from, _)) if from == a.name => format!("The other {cli} accounts copy it when you press Copy now."),
        Some((from, true)) => format!("Its own now: {}, whose settings the others copied, is gone.", source(from)),
        Some((from, false)) if every => format!("A copy of {}, made anew at every start. Change it there.", source(from)),
        Some((from, false)) => format!("A copy of {}, made when you press Copy now. Change it there.", source(from)),
    }
}

fn room(l: &Limits, now_ms: u64) -> Option<(String, String, Option<f32>)> {
    if !l.have_usage || l.windows.is_empty() {
        return None;
    }
    let plan = l.plan.as_ref().map(|plan| format!("{plan} · ")).unwrap_or_default();
    // Of one that has started over nothing is known until it is read again.
    let live = l.windows.iter().filter(|w| !w.started_over(now_ms));
    let Some(top) = live.reduce(|a, b| if b.used > a.used { b } else { a }) else {
        let say = " is signed in. Its limits have started over since Luna read them.";
        return Some((say.into(), format!("{plan}limits started over"), None));
    };
    let (name, pct) = (limit(top), percent(top.used));
    let when = when(top.resets_at.as_deref());
    let say = if pct >= 100 {
        let again = match (&top.only, when) {
            (Some(only), Some(when)) => format!(" It can use {only} again {when}."),
            (None, Some(when)) => format!(" It can work again {when}."),
            (_, None) => String::new(),
        };
        format!(" has used up its {name}.{again}")
    } else if pct >= CLOSE {
        let over = when.map(|when| format!(" It starts over {when}.")).unwrap_or_default();
        format!(" is close to its {name}: {pct}% is used.{over}")
    } else {
        format!(" has room: {pct}% of its {name} is used.")
    };
    let line = if pct >= 100 { format!("{name} used up") } else { format!("{plan}{pct}% of its {name} used") };
    Some((say, line, Some(top.used)))
}

/// `now_ms`, the time that says which limits have started over.
pub(super) fn standing(a: &Account, limits: Option<&LimitsState>, now_ms: u64) -> Standing {
    let who = company(a.provider);
    let own = format!("Opens {}'s own sign-in here.", a.provider.label());
    let says =
        |after: &str, line: &str| Standing { say: (String::new(), after.into()), line: line.into(), marked: false, used: None, main: None };
    if let Some(block) = &a.blocked {
        let hint = format!("Settle it with {who} first. Luna uses the account again once a prompt there is answered.");
        return Standing {
            say: (format!("{who} refuses "), format!(": {}", block.reason)),
            marked: true,
            main: Some(("Sign in again", hint)),
            ..says("", &format!("refused by {who}"))
        };
    }
    match limits {
        None | Some(LimitsState::Loading) => {
            Standing { say: ("Luna is reading how ".into(), " stands…".into()), ..says("", "reading…") }
        }
        Some(LimitsState::Failed(_)) => Standing {
            // Whether it is signed in was not read either.
            main: Some(("Sign in", format!("{own} Only if it is signed out."))),
            ..says(": Luna could not read whether it is signed in and how much of it is used.", "limits not known")
        },
        Some(LimitsState::Got(l)) if !l.signed_in => Standing {
            marked: true,
            main: Some(("Sign in", own)),
            ..says(" is not signed in, so no chat or helper can work on it.", "not signed in")
        },
        // Refused: whatever was read before is old. Signing in again is
        // offered, as it is one thing that lifts a refusal.
        Some(LimitsState::Got(l)) if l.usage_refused => Standing {
            used: room(l, now_ms).and_then(|(_, _, used)| used),
            main: Some(("Sign in again", format!("Only if a Refresh is refused too. {own}"))),
            ..says(&format!(" is signed in, but {who} refuses to report how much of it is used."), "usage refused")
        },
        Some(LimitsState::Got(l)) => match room(l, now_ms) {
            Some((say, line, used)) => Standing { used, ..says(&say, &line) },
            None => {
                let plan = l.plan.as_ref().map(|plan| format!(" on {plan}")).unwrap_or_default();
                says(&format!(" is signed in{plan}. How much of it is used is not known."), "limits not known")
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::super::Block;
    use super::*;

    fn account(provider: Provider) -> Account {
        Account { provider, name: "work".into(), path: "C:\\accounts\\work".into(), blocked: None }
    }

    fn window(label: &str, used: f32) -> UsageWindow {
        UsageWindow { label: label.into(), used, ..Default::default() }
    }

    fn signed(windows: Vec<UsageWindow>) -> LimitsState {
        LimitsState::Got(Limits {
            signed_in: true,
            plan: Some("Max".into()),
            have_usage: !windows.is_empty(),
            windows,
            ..Default::default()
        })
    }

    /// Every state an account can be in: its sentence, its line, whether the
    /// list marks it, and its main button.
    #[test]
    fn a_state_has_its_sentence_its_line_and_its_button() {
        let fable = UsageWindow { only: Some("Fable".into()), ..window("Weekly (Fable)", 1.) };
        let refused =
            Account { blocked: Some(Block { reason: "Verification required.".into(), last_seen_at_ms: 0 }), ..account(Provider::Codex) };
        let claude = account(Provider::Claude);
        let table: Vec<(&Account, Option<LimitsState>, &str, &str, bool, Option<&str>)> = vec![
            (&claude, None, "Luna is reading how * stands…", "reading…", false, None),
            (&claude, Some(LimitsState::Loading), "Luna is reading how * stands…", "reading…", false, None),
            (
                &claude,
                Some(LimitsState::Failed("no answer".into())),
                "*: Luna could not read whether it is signed in and how much of it is used.",
                "limits not known",
                false,
                Some("Sign in"),
            ),
            (
                &claude,
                Some(LimitsState::Got(Limits::default())),
                "* is not signed in, so no chat or helper can work on it.",
                "not signed in",
                true,
                Some("Sign in"),
            ),
            (
                &refused,
                Some(signed(vec![window("week", 0.2)])),
                "OpenAI refuses *: Verification required.",
                "refused by OpenAI",
                true,
                Some("Sign in again"),
            ),
            (&claude, Some(signed(vec![])), "* is signed in on Max. How much of it is used is not known.", "limits not known", false, None),
            (
                &claude,
                Some(signed(vec![window("5 hours", 0.42), window("Weekly", 0.4)])),
                "* has room: 42% of its 5-hour limit is used.",
                "Max · 42% of its 5-hour limit used",
                false,
                None,
            ),
            (
                &claude,
                Some(signed(vec![window("5 hours", 0.1), window("week", 0.695)])),
                "* is close to its weekly limit: 70% is used.",
                "Max · 70% of its weekly limit used",
                false,
                None,
            ),
            (
                &claude,
                Some(signed(vec![window("5 hours", 0.995)])),
                "* is close to its 5-hour limit: 99% is used.",
                "Max · 99% of its 5-hour limit used",
                false,
                None,
            ),
            (&claude, Some(signed(vec![window("3 days", 1.)])), "* has used up its 3-day limit.", "3-day limit used up", false, None),
            (
                &claude,
                Some(signed(vec![window("5 hours", 0.1), fable])),
                "* has used up its weekly limit for Fable.",
                "weekly limit for Fable used up",
                false,
                None,
            ),
        ];
        for (a, limits, say, line, marked, main) in table {
            let is = standing(a, limits.as_ref(), 0);
            assert_eq!(format!("{}*{}", is.say.0, is.say.1), say);
            assert_eq!((is.line.as_str(), is.marked, is.main.as_ref().map(|(label, _)| *label)), (line, marked, main), "{say}");
        }
    }

    /// When a limit that is used up starts over: the account works again
    /// then, or only the model the limit is for does.
    #[test]
    fn a_used_up_limit_says_when_the_account_works_again() {
        let at = |only: Option<&str>| UsageWindow {
            only: only.map(str::to_owned),
            resets_at: Some("2020-01-02T12:00:00Z".into()),
            ..window("Weekly", 1.)
        };
        let say = |w| standing(&account(Provider::Claude), Some(&signed(vec![w])), 0).say.1;
        assert!(say(at(None)).contains(" It can work again on Thu 2 Jan at "), "{}", say(at(None)));
        assert!(say(at(Some("Fable"))).contains(" It can use Fable again on Thu 2 Jan at "));
    }

    /// Numbers read before a limit started over say nothing of it any more:
    /// the fullest of the others counts, if there is one.
    #[test]
    fn a_limit_that_has_started_over_is_not_used_up() {
        let reset = 1_577_966_400_000;
        let used_up = UsageWindow { resets_at: Some("2020-01-02T12:00:00Z".into()), ..window("5 hours", 1.) };
        let is = |windows, now| standing(&account(Provider::Claude), Some(&signed(windows)), now);
        assert_eq!(is(vec![used_up.clone()], reset - 1).line, "5-hour limit used up");
        let after = is(vec![used_up.clone(), window("Weekly", 0.3)], reset);
        assert_eq!((after.say.1.as_str(), after.used), (" has room: 30% of its weekly limit is used.", Some(0.3)));
        let after = is(vec![used_up], reset);
        assert_eq!(after.say.1, " is signed in. Its limits have started over since Luna read them.");
        assert_eq!((after.line.as_str(), after.used), ("Max · limits started over", None));
    }

    #[test]
    fn the_settings_of_an_account_are_no_copy_of_one_that_is_gone() {
        let a = account(Provider::Claude);
        for (from, every, says) in [
            (None, true, "Its own, shared with no other account."),
            (Some(("work", false)), true, "The other Claude Code accounts copy it at every start."),
            (Some(("home", false)), true, "A copy of claude/home, made anew at every start. Change it there."),
            (Some(("home", false)), false, "A copy of claude/home, made when you press Copy now. Change it there."),
            (Some(("home", true)), true, "Its own now: claude/home, whose settings the others copied, is gone."),
        ] {
            assert_eq!(copied(&a, from, every), says);
        }
    }

    #[test]
    fn a_limit_of_any_length_or_name_reads_in_a_sentence() {
        for (label, name) in [
            ("5 hours", "5-hour limit"),
            ("1 day", "1-day limit"),
            ("45 min", "45-min limit"),
            ("limit", "limit"),
            ("Spark limit", "Spark limit"),
            ("Extra usage", "Extra usage limit"),
        ] {
            assert_eq!(limit(&window(label, 0.)), name);
        }
    }
}
