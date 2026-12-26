//! Which account a spawn runs on: the one named, or the first of a list with
//! room in its usage windows (`pick_from_list`), among those agents may use.

use crate::agents::registry::reg;
use crate::provider::Provider;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// The accounts agents may use, each with its folder. An error while the
/// settings were never read: which ones the person closed is not known.
pub(in crate::agents) fn allowed_account_dirs() -> Result<Vec<crate::accounts::AccountInfo>, String> {
    let blocked = crate::settings::known()?.agent_blocked_accounts;
    Ok(crate::accounts::list_accounts()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !blocked.iter().any(|b| b == &format!("{}/{}", a.provider.as_str(), a.name)))
        .collect())
}

/// Whether an account folder holds a login its CLI can start on: Claude
/// Code's OAuth refresh token by the panel's rule (`oauth::signed_in`), or
/// Codex's ChatGPT tokens or API key, none of them blank. A helper sent to an
/// account nobody signed in to sits on a login screen; one whose tokens the
/// CLI blanked after a refused refresh, or whose refresh token has run out,
/// does too.
pub(in crate::agents) fn signed_in(provider: Provider, account_path: &str) -> bool {
    let read = |file: &str| {
        std::fs::read_to_string(std::path::Path::new(account_path).join(file))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    };
    match provider {
        Provider::Claude => read(".credentials.json").is_some_and(|v| crate::claude::oauth::signed_in(&v["claudeAiOauth"])),
        Provider::Codex => read("auth.json").is_some_and(|v| codex_login(&v)),
    }
}

/// Codex's ChatGPT login (`chatgpt_login`) or its API key, not blank.
fn codex_login(auth: &serde_json::Value) -> bool {
    crate::codex::limits::chatgpt_login(auth) || auth["OPENAI_API_KEY"].as_str().is_some_and(|k| !k.trim().is_empty())
}

/// How a list of accounts came down to one.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountChoice {
    pub account: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedAccount>,
    /// Why this one: the first with room, and how full it is; the full list's
    /// best; or the first signed in, its usage not known yet.
    pub why: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SkippedAccount {
    pub account: String,
    pub why: String,
}

/// At this share of a usage window an account counts as spent when a spawn
/// lists several: usage is as old as the window's last fetch and a helper's
/// turn can use up what is left, stopping it on its limit mid-work.
const ACCOUNT_SPENT_PCT: f64 = 95.0;

/// The windows of an account's usage (as `account_usage` keeps it) that are
/// still running, with the percent used: one past its reset says nothing any
/// more, usage being only as fresh as the window's last fetch. None when it
/// has no figures yet.
fn usage_windows(usage: Option<&serde_json::Value>, now_ms: u64) -> Option<Vec<(String, f64)>> {
    let limits = usage?["limits"].as_array().filter(|l| !l.is_empty())?;
    let over = |l: &serde_json::Value| {
        l["resetsAt"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()).is_some_and(|t| t.as_millisecond() <= now_ms as i64)
    };
    Some(
        limits
            .iter()
            .filter(|l| !over(l))
            .filter_map(|l| Some((l["label"].as_str().unwrap_or("usage").to_string(), l["usedPct"].as_f64()?)))
            .collect(),
    )
}

/// What follows a figure of an account whose usage was refused since it was
/// read (the row's `old`).
fn old_mark(row: Option<&serde_json::Value>) -> &'static str {
    match row {
        Some(row) if row["old"] == true => " (old)",
        _ => "",
    }
}

/// The provider a list of accounts runs on: one that has every name agents may
/// use at all, the caller's first. An account name can exist under both.
pub(in crate::agents) fn list_provider(
    names: &[String],
    allowed: &[crate::accounts::AccountInfo],
    asked: Option<Provider>,
    mine: Provider,
) -> Result<Provider, String> {
    let known: Vec<&String> = names.iter().filter(|n| allowed.iter().any(|a| a.name == **n)).collect();
    let other = if mine == Provider::Claude { Provider::Codex } else { Provider::Claude };
    let order = asked.map_or(vec![mine, other], |p| vec![p]);
    order.into_iter().find(|p| known.iter().all(|n| allowed.iter().any(|a| a.provider == *p && a.name == **n))).ok_or_else(|| match asked {
        Some(p) => format!("the accounts in the list must all be {} accounts", p.as_str()),
        None => "the accounts in the list must all be of one provider".to_string(),
    })
}

/// The first account of the list that is there, signed in and has room in all
/// its windows; failing that, of those signed in, the one with the most room.
/// Unknown usage is no reason to pass over an account the caller put first.
/// An account is judged by the windows its provider reported, whatever they
/// are called: one it did not send counts neither as room nor as full, and
/// an account with none at all is taken like one whose usage is unknown.
pub(in crate::agents) fn pick_from_list(
    names: &[String],
    provider: Provider,
    allowed: &[crate::accounts::AccountInfo],
    usage: &HashMap<String, serde_json::Value>,
    signed_in: impl Fn(&crate::accounts::AccountInfo) -> bool,
    now_ms: u64,
) -> Result<(crate::accounts::AccountInfo, AccountChoice), String> {
    let mut skipped: Vec<SkippedAccount> = Vec::new();
    // Signed in, over the line: what is left if nothing qualifies.
    let mut spent: Vec<(&crate::accounts::AccountInfo, f64, &str)> = Vec::new();
    for name in names {
        let mut skip = |why: String| skipped.push(SkippedAccount { account: name.clone(), why });
        let Some(a) = allowed.iter().find(|a| a.provider == provider && a.name == *name) else {
            skip(format!("no {} account of that name is available to agents", provider.as_str()));
            continue;
        };
        if let Err(why) = crate::account_blocks::check(provider, &a.path) {
            skip(why);
            continue;
        }
        if !signed_in(a) {
            skip("not signed in".into());
            continue;
        }
        let row = usage.get(&format!("{}/{}", provider.as_str(), a.name));
        let windows = usage_windows(row, now_ms);
        let old = old_mark(row);
        let fullest = windows.iter().flatten().max_by(|x, y| x.1.total_cmp(&y.1));
        match fullest {
            Some((label, pct)) if *pct >= ACCOUNT_SPENT_PCT => {
                skip(format!("{label} at {pct:.0}%{old}"));
                spent.push((a, *pct, old));
            }
            _ => {
                let why = match (&windows, fullest) {
                    (None, _) => "the first in the list signed in; its usage is not known yet".to_string(),
                    (Some(_), None) => "the first in the list with room: its windows have reset since Luna last read them".to_string(),
                    (Some(_), Some((label, pct))) => {
                        format!("the first in the list with room in every window (under {ACCOUNT_SPENT_PCT:.0}%); the fullest, {label}, is at {pct:.0}%{old}")
                    }
                };
                return Ok((a.clone(), AccountChoice { account: a.name.clone(), skipped, why }));
            }
        }
    }
    if let Some((a, pct, old)) = spent.iter().min_by(|x, y| x.1.total_cmp(&y.1)) {
        skipped.retain(|s| s.account != a.name);
        let why = format!(
            "every signed-in account in the list is at {ACCOUNT_SPENT_PCT:.0}% or more of a window; this one has the most room, at {pct:.0}%{old}"
        );
        return Ok(((*a).clone(), AccountChoice { account: a.name.clone(), skipped, why }));
    }
    if names.is_empty() {
        return Err("the account list is empty".into());
    }
    let why: Vec<String> = skipped.iter().map(|s| format!("{}: {}", s.account, s.why)).collect();
    Err(format!("no account in the list can take a helper ({}); luna_account_list shows the ones that can", why.join("; ")))
}

/// Each account's usage as the window shows it, by `provider/name`, sent
/// whenever it changes: `luna_account_list` passes it on, so an agent picks an
/// account by the numbers the user sees — and the core asks no usage
/// endpoint of its own, which would only draw their 429s sooner. Each send is
/// a call of its own in the window, so a later one can come first: each
/// sender (`sender`, a window's run) numbers its sends (`seq`), and one older
/// than the last taken from that sender is dropped. Whichever window sent
/// it, the sends are merged per account (`merged`), so no older reading
/// replaces a newer one: a window started again may be overtaken by a send
/// of the last one's still on its way, and its first sends have nothing yet.
/// One whose connection has ended by the time it is taken (`open`), however
/// long the accounts took to list, is dropped: the accounts may be others by
/// then, and nobody is left to send them again.
pub fn account_usage(usage: HashMap<String, serde_json::Value>, sender: Option<String>, seq: Option<u64>, open: impl Fn() -> bool) {
    // The accounts there are, read before the registry is taken: one held or
    // sent that is not among them was deleted, and goes.
    let listed: Option<HashSet<String>> =
        crate::accounts::list_accounts().ok().map(|list| list.into_iter().map(|a| format!("{}/{}", a.provider.as_str(), a.name)).collect());
    let mut reg = reg().lock().unwrap_or_else(|e| e.into_inner());
    if open() {
        take_usage(&mut reg, usage, sender, seq, listed.as_ref());
    }
}

/// The send taken, or dropped as overtaken.
fn take_usage(
    reg: &mut super::super::registry::Registry,
    usage: HashMap<String, serde_json::Value>,
    sender: Option<String>,
    seq: Option<u64>,
    listed: Option<&HashSet<String>>,
) {
    if let (Some(sender), Some(seq)) = (sender, seq) {
        if !take_send(&mut reg.usage_seqs, sender, seq) {
            return;
        }
    }
    reg.usage = merged(&reg.usage, usage, listed);
}

/// The usage held once `sent` is taken, per account: the reading taken later
/// (`takenAt`) stands. An account the send has with no time (no numbers yet:
/// a window just started) or leaves out keeps a dated reading held, unless it
/// was just made (`made`: an account made again at a name keeps nothing of
/// the last one's). A reading held over one that says usage was refused
/// (`old`) is old too. What is no longer an account (`listed`) is dropped,
/// sent or held; where the accounts cannot be read, the sent ones alone stand.
fn merged(
    held: &HashMap<String, serde_json::Value>,
    sent: HashMap<String, serde_json::Value>,
    listed: Option<&HashSet<String>>,
) -> HashMap<String, serde_json::Value> {
    let taken = |v: &serde_json::Value| v["takenAt"].as_str().and_then(|s| s.parse::<jiff::Timestamp>().ok());
    let mut out = HashMap::new();
    for (key, new) in sent.into_iter().filter(|(key, _)| listed.is_none_or(|l| l.contains(key))) {
        let made = new["made"].as_bool().unwrap_or(false);
        let keep = held.get(&key).filter(|old| match (taken(old), taken(&new)) {
            (Some(old_at), Some(new_at)) => old_at > new_at,
            (Some(_), None) => !made,
            _ => false,
        });
        let row = match keep {
            Some(held) => {
                let mut held = held.clone();
                if new["old"] == true {
                    held["old"] = true.into();
                }
                held
            }
            None => new,
        };
        out.insert(key, row);
    }
    for (key, old) in held {
        if !out.contains_key(key) && taken(old).is_some() && listed.is_some_and(|l| l.contains(key)) {
            out.insert(key.clone(), old.clone());
        }
    }
    out
}

/// How many senders' counts are kept: each window's run is a sender of its
/// own and a core outlives many. A send is late by seconds, so one of a run
/// this many before the last is not on its way any more.
const SENDERS_KEPT: usize = 8;

/// Takes send `seq` of `sender`, unless one as new was taken from it before.
fn take_send(seqs: &mut Vec<(String, u64)>, sender: String, seq: u64) -> bool {
    if let Some(at) = seqs.iter().position(|(s, _)| *s == sender) {
        if seq <= seqs[at].1 {
            return false;
        }
        seqs.remove(at);
    }
    seqs.push((sender, seq));
    if seqs.len() > SENDERS_KEPT {
        seqs.remove(0);
    }
    true
}

/// Account names the user has switched off for agents, as `provider/name`.
pub fn agent_blocked_accounts() -> Vec<String> {
    crate::settings::get().agent_blocked_accounts
}

/// Switches an account on or off for agents: the list `allowed_account_dirs`
/// leaves out of every spawn's choice. A name no account could have (accounts.rs
/// `validate_name`) is refused before the settings are touched. The list,
/// as it is after.
pub fn set_agent_account(provider: Provider, name: String, allowed: bool) -> Result<Vec<String>, String> {
    crate::accounts::validate_name(&name)?;
    let key = format!("{}/{}", provider.as_str(), name);
    crate::settings::update(|s| open_account(s, &key, allowed))?;
    Ok(crate::settings::get().agent_blocked_accounts)
}

pub(crate) fn open_account(s: &mut crate::settings::Settings, key: &str, open: bool) {
    s.agent_blocked_accounts.retain(|k| k != key);
    if !open {
        s.agent_blocked_accounts.push(key.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A send older than the last taken from its window is dropped, each
    /// window counted on its own: a newer one is taken, and so is the first
    /// of a window started again, and a late one of the last window's is
    /// still held to that window's count.
    #[test]
    fn an_older_usage_send_is_dropped() {
        let mut seqs = Vec::new();
        let mut take = |sender: &str, seq| take_send(&mut seqs, sender.into(), seq);
        assert!(take("w1", 5), "the first is taken");
        assert!(take("w2", 2));
        assert!(!take("w1", 5), "the same again");
        assert!(!take("w1", 4), "an older one that came late, after w2's");
        assert!(take("w1", 6));
        assert!(take("w3", 1), "another window's run starts its own count");
    }

    /// A send that comes after a later one of its window's changes nothing:
    /// not a reading with no time, which the merge would take, nor an account
    /// it still has.
    #[test]
    fn an_overtaken_send_changes_nothing() {
        let mut reg = crate::agents::registry::Registry::default();
        let at = |t: Option<&str>| serde_json::json!({ "signedIn": true, "limits": [], "takenAt": t, "made": t.is_none() });
        let listed = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<HashSet<String>>();
        let newer = [("claude/work".to_string(), at(Some("2026-11-22T10:05:00Z")))];
        take_usage(&mut reg, newer.into(), Some("w1".into()), Some(2), Some(&listed(&["claude/work"])));
        let held = reg.usage.clone();
        let older = [("claude/work".to_string(), at(None)), ("claude/gone".to_string(), at(Some("2026-11-22T10:00:00Z")))];
        take_usage(&mut reg, older.into(), Some("w1".into()), Some(1), Some(&listed(&["claude/work", "claude/gone"])));
        assert_eq!(reg.usage, held);
    }

    /// A send whose window has gone while the accounts were listed changes
    /// nothing, its count included.
    #[test]
    fn a_send_of_a_window_that_is_gone_changes_nothing() {
        account_usage(HashMap::new(), Some("gone-window".into()), Some(1), || false);
        let reg = reg().lock().unwrap_or_else(|e| e.into_inner());
        assert!(!reg.usage_seqs.iter().any(|(sender, _)| sender == "gone-window"));
    }

    /// A core that outlives any number of windows keeps the counts of the
    /// latest alone, and the one still sending is never among those let go.
    #[test]
    fn only_the_latest_windows_counts_are_kept() {
        let mut seqs = Vec::new();
        for run in 0..100 {
            assert!(take_send(&mut seqs, "still open".into(), run + 1));
            assert!(take_send(&mut seqs, format!("run {run}"), 3));
            assert!(seqs.len() <= SENDERS_KEPT);
        }
        assert!(!take_send(&mut seqs, "still open".into(), 100));
        assert!(!take_send(&mut seqs, "run 98".into(), 2), "the last window's late send");
    }

    /// Whichever window sent it, an account's older reading does not replace
    /// a newer one, nor does one with no time or none at all; one just made
    /// does, and an account deleted goes.
    #[test]
    fn an_older_reading_of_an_account_keeps_the_newer() {
        let at = |t: Option<&str>, pct: i64| serde_json::json!({ "signedIn": true, "limits": [{ "usedPct": pct }], "takenAt": t });
        let held: HashMap<String, serde_json::Value> = [
            ("claude/work".to_string(), at(Some("2026-11-22T10:05:00Z"), 50)),
            ("codex/home".to_string(), at(Some("2026-11-22T10:00:00Z"), 10)),
            ("claude/fresh".to_string(), at(Some("2026-11-22T10:00:00Z"), 70)),
        ]
        .into();
        let sent: HashMap<String, serde_json::Value> = [
            ("claude/work".to_string(), at(Some("2026-11-22T10:01:00Z"), 20)),
            ("codex/home".to_string(), at(Some("2026-11-22T10:02:00Z"), 30)),
            ("claude/fresh".to_string(), at(None, 0)),
            ("claude/new".to_string(), at(Some("2026-11-22T09:00:00Z"), 5)),
        ]
        .into();
        let listed: HashSet<String> = ["claude/work", "codex/home", "claude/fresh", "claude/new"].map(String::from).into();
        let got = merged(&held, sent.clone(), Some(&listed));
        assert_eq!(got["claude/work"]["limits"][0]["usedPct"], 50, "the older reading came late");
        assert_eq!(got["codex/home"]["limits"][0]["usedPct"], 30);
        assert_eq!(got["claude/fresh"]["limits"][0]["usedPct"], 70, "a window just started, nothing yet: kept");
        assert_eq!(got["claude/new"]["limits"][0]["usedPct"], 5);

        // A window that was refused and has no reading marks the one held.
        let mut refused = sent.clone();
        refused.insert("claude/fresh".into(), serde_json::json!({ "signedIn": true, "limits": [], "takenAt": null, "old": true }));
        let got = merged(&held, refused, Some(&listed));
        assert_eq!((got["claude/fresh"]["limits"][0]["usedPct"].clone(), got["claude/fresh"]["old"].clone()), (70.into(), true.into()));

        // An account made again at its name keeps nothing of the last one's.
        let mut made = sent.clone();
        made.insert("claude/fresh".into(), serde_json::json!({ "signedIn": false, "limits": [], "takenAt": null, "made": true }));
        assert_eq!(merged(&held, made, Some(&listed))["claude/fresh"]["takenAt"], serde_json::Value::Null);

        // Left out of a send: kept while it is an account, gone once deleted,
        // and not kept where the accounts cannot be read.
        let few: HashMap<String, serde_json::Value> = [("claude/work".to_string(), at(Some("2026-11-22T10:06:00Z"), 60))].into();
        let got = merged(&held, few.clone(), Some(&listed));
        assert_eq!(
            (got["claude/work"]["limits"][0]["usedPct"].clone(), got["codex/home"]["limits"][0]["usedPct"].clone()),
            (60.into(), 10.into())
        );
        let deleted: HashSet<String> = ["claude/work", "claude/fresh"].map(String::from).into();
        let got = merged(&held, few.clone(), Some(&deleted));
        assert!(!got.contains_key("codex/home") && got.contains_key("claude/fresh"));
        assert_eq!(merged(&held, few, None).len(), 1);
        // Deleted since it was sent: not there again.
        let got = merged(&held, sent, Some(&deleted));
        assert!(!got.contains_key("codex/home") && !got.contains_key("claude/new") && got.contains_key("claude/work"), "{got:?}");
    }

    fn account(provider: Provider, name: &str) -> crate::accounts::AccountInfo {
        crate::accounts::AccountInfo { provider, name: name.into(), path: format!("C:\\acc\\{name}") }
    }

    #[test]
    fn quota_selection_skips_a_provider_block_even_with_room() {
        use crate::account_blocks::{self, Observation, Reason};
        let dir = crate::paths::data_dir().join(format!("account-block-test-{}", crate::secret::random_hex(8)));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.to_string_lossy().into_owned();
        let id = crate::accounts::folder_identity(&path).unwrap();
        let mut blocked = account(Provider::Claude, "first");
        blocked.path = path;
        let allowed = [blocked, account(Provider::Claude, "second")];
        let accounts = names(&["first", "second"]);
        let usage = used(&[("first", &[("week", 10.0)]), ("second", &[("week", 80.0)])]);
        let pick = || pick_from_list(&accounts, Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();

        account_blocks::observe(&allowed[0].path, Some(&id), Observation { at: 1, blocked: Some(Reason::VerificationRequired) });
        let (picked, choice) = pick();
        assert_eq!(picked.name, "second");
        assert!(choice.skipped[0].why.contains("verification"));
        assert!(account_blocks::check(Provider::Claude, &allowed[0].path).unwrap_err().contains("verification"));

        account_blocks::observe(&allowed[0].path, Some(&id), Observation { at: 2, blocked: None });
        assert_eq!(pick().0.name, "first");
        crate::settings::update(|s| {
            s.provider_account_health.remove(&id);
        })
        .unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    /// One window per figure, resetting far ahead.
    fn used(pairs: &[(&str, &[(&str, f64)])]) -> HashMap<String, serde_json::Value> {
        pairs
            .iter()
            .map(|(name, windows)| {
                let limits: Vec<_> = windows
                    .iter()
                    .map(|(label, pct)| serde_json::json!({ "label": label, "usedPct": pct, "resetsAt": "2999-01-01T00:00:00Z" }))
                    .collect();
                (format!("claude/{name}"), serde_json::json!({ "limits": limits }))
            })
            .collect()
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_list_takes_the_first_with_room_and_says_what_it_passed_over() {
        let allowed = [account(Provider::Claude, "a"), account(Provider::Claude, "b"), account(Provider::Claude, "c")];
        let usage = used(&[("a", &[("5 hours", 97.0), ("week", 10.0)]), ("b", &[("5 hours", 94.0)]), ("c", &[("5 hours", 1.0)])]);
        let (taken, choice) = pick_from_list(&names(&["a", "b", "c"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();
        assert_eq!(taken.name, "b", "under the line, and before c");
        assert_eq!(choice.account, "b");
        assert_eq!(choice.skipped, [SkippedAccount { account: "a".into(), why: "5 hours at 97%".into() }]);
        assert_eq!(choice.why, "the first in the list with room in every window (under 95%); the fullest, 5 hours, is at 94%");
    }

    /// Figures usage was refused after are said to be old wherever the choice
    /// says them.
    #[test]
    fn a_choice_says_which_figures_are_old() {
        let allowed = [account(Provider::Claude, "a"), account(Provider::Claude, "b")];
        let old = |windows: &[(&str, &[(&str, f64)])]| {
            let mut usage = used(windows);
            usage.values_mut().for_each(|row| row["old"] = true.into());
            usage
        };
        let pick = |usage| pick_from_list(&names(&["a", "b"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap().1;
        let choice = pick(old(&[("a", &[("week", 97.0)]), ("b", &[("week", 20.0)])]));
        assert_eq!(choice.skipped[0].why, "week at 97% (old)");
        assert!(choice.why.ends_with("the fullest, week, is at 20% (old)"), "{}", choice.why);
        let choice = pick(old(&[("a", &[("week", 99.0)]), ("b", &[("week", 96.0)])]));
        assert!(choice.why.ends_with("the most room, at 96% (old)"), "{}", choice.why);
    }

    #[test]
    fn a_window_the_provider_did_not_send_counts_for_nothing() {
        let allowed = [account(Provider::Claude, "a"), account(Provider::Claude, "b"), account(Provider::Claude, "c")];
        // No "5 hours" anywhere, as the endpoint answered on 2026-11-09, and a
        // window of a kind Luna does not know counting like any other.
        let usage = used(&[("a", &[("week", 96.0)]), ("b", &[("week", 20.0), ("monthly", 97.0)]), ("c", &[("week", 30.0)])]);
        let (taken, choice) = pick_from_list(&names(&["a", "b", "c"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();
        assert_eq!(taken.name, "c");
        let skipped: Vec<(&str, &str)> = choice.skipped.iter().map(|s| (s.account.as_str(), s.why.as_str())).collect();
        assert_eq!(skipped, [("a", "week at 96%"), ("b", "monthly at 97%")]);
        assert_eq!(choice.why, "the first in the list with room in every window (under 95%); the fullest, week, is at 30%");

        // Every one spent: the most room is read off the windows each has.
        let usage = used(&[("a", &[("week", 99.0)]), ("b", &[("monthly", 96.0)])]);
        let (taken, choice) = pick_from_list(&names(&["a", "b"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();
        assert_eq!(taken.name, "b");
        assert!(choice.why.contains("the most room, at 96%"), "{}", choice.why);

        // None sent at all: taken in its turn, as usage not known.
        let usage = used(&[("a", &[])]);
        let (taken, choice) = pick_from_list(&names(&["a", "b"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();
        assert_eq!(taken.name, "a");
        assert_eq!(choice.why, "the first in the list signed in; its usage is not known yet");
    }

    #[test]
    fn a_list_passes_over_who_is_not_signed_in_or_not_allowed() {
        let allowed = [account(Provider::Claude, "out"), account(Provider::Claude, "in")];
        let (taken, choice) =
            pick_from_list(&names(&["blocked", "out", "in"]), Provider::Claude, &allowed, &HashMap::new(), |a| a.name == "in", 0).unwrap();
        assert_eq!(taken.name, "in");
        assert_eq!(choice.skipped.len(), 2);
        assert_eq!(choice.skipped[1].why, "not signed in");
        assert_eq!(choice.why, "the first in the list signed in; its usage is not known yet");
    }

    /// Tokens the CLI blanked, a file left with blanks, or a refresh token
    /// past its end are no login: a helper sent there would sit on a login
    /// screen.
    #[test]
    fn blank_tokens_are_not_signed_in() {
        let dir = std::env::temp_dir().join(format!("luna-spawn-signed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.to_string_lossy().into_owned();
        let claude = |body: &str| {
            std::fs::write(dir.join(".credentials.json"), body).unwrap();
            signed_in(Provider::Claude, &p)
        };
        assert!(claude(r#"{"claudeAiOauth":{"accessToken":"at","refreshToken":"rt","expiresAt":1}}"#));
        assert!(!claude(r#"{"claudeAiOauth":{"accessToken":"","refreshToken":"","expiresAt":0}}"#));
        assert!(!claude(r#"{"claudeAiOauth":{"refreshToken":"  "}}"#));
        assert!(!claude(r#"{"claudeAiOauth":{"accessToken":"at"}}"#));
        // A refresh token past its end is no login either, as the panel says.
        assert!(!claude(r#"{"claudeAiOauth":{"refreshToken":"rt","refreshTokenExpiresAt":1}}"#));
        assert!(claude(r#"{"claudeAiOauth":{"refreshToken":"rt","refreshTokenExpiresAt":99999999999999}}"#));
        // Luna's own refresh turned down: the file it leaves is no login to
        // the core either, read afresh.
        assert!(claude(r#"{"claudeAiOauth":{"accessToken":"at","refreshToken":"rt-refused","expiresAt":1,"scopes":[]}}"#));
        assert!(crate::claude::oauth::refused_for_test(&p));
        assert!(!signed_in(Provider::Claude, &p));
        let codex = |body: &str| {
            std::fs::write(dir.join("auth.json"), body).unwrap();
            signed_in(Provider::Codex, &p)
        };
        assert!(codex(r#"{"tokens":{"access_token":"at","refresh_token":"rt"}}"#));
        assert!(codex(r#"{"OPENAI_API_KEY":"sk-1","tokens":null}"#));
        assert!(codex(r#"{"auth_mode":"chatgptAuthTokens","tokens":{"access_token":"at","refresh_token":""}}"#));
        assert!(!codex(r#"{"tokens":{"access_token":"","refresh_token":"","id_token":""}}"#));
        assert!(!codex(r#"{"OPENAI_API_KEY":" ","tokens":{}}"#));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_list_comes_down_to_the_most_room() {
        let allowed = [account(Provider::Claude, "a"), account(Provider::Claude, "b"), account(Provider::Claude, "c")];
        let usage = used(&[("a", &[("week", 100.0)]), ("b", &[("week", 96.0), ("5 hours", 20.0)]), ("c", &[("week", 99.0)])]);
        let (taken, choice) = pick_from_list(&names(&["a", "b", "c"]), Provider::Claude, &allowed, &usage, |_| true, 0).unwrap();
        assert_eq!(taken.name, "b");
        assert_eq!(choice.skipped.iter().map(|s| s.account.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert!(choice.why.contains("the most room, at 96%"), "{}", choice.why);
    }

    #[test]
    fn a_list_with_nobody_to_take_it_is_an_error() {
        let allowed = [account(Provider::Claude, "a")];
        let e = pick_from_list(&names(&["a", "gone"]), Provider::Claude, &allowed, &HashMap::new(), |_| false, 0).err().unwrap();
        assert!(e.contains("a: not signed in") && e.contains("gone: no claude account"), "{e}");
        assert!(pick_from_list(&[], Provider::Claude, &allowed, &HashMap::new(), |_| true, 0).err().unwrap().contains("empty"));
    }

    #[test]
    fn a_window_past_its_reset_no_longer_counts() {
        let allowed = [account(Provider::Claude, "a")];
        let usage: HashMap<String, serde_json::Value> = [(
            "claude/a".to_string(),
            serde_json::json!({ "limits": [{ "label": "5 hours", "usedPct": 100, "resetsAt": "2026-01-01T00:00:00+00:00" }] }),
        )]
        .into();
        let before = "2025-12-31T00:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
        let after = "2026-01-02T00:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond() as u64;
        let pick = |now| pick_from_list(&names(&["a"]), Provider::Claude, &allowed, &usage, |_| true, now).unwrap().1;
        assert!(pick(before).why.contains("the most room, at 100%"), "spent, and the only one");
        assert!(pick(after).why.contains("reset since"), "the figure is from before the reset");
    }

    #[test]
    fn a_list_is_of_one_provider() {
        let allowed = [
            account(Provider::Claude, "c"),
            account(Provider::Codex, "x"),
            account(Provider::Claude, "both"),
            account(Provider::Codex, "both"),
        ];
        let of = |list: &[&str], asked| list_provider(&names(list), &allowed, asked, Provider::Claude);
        assert_eq!(of(&["c", "both"], None), Ok(Provider::Claude));
        assert_eq!(of(&["x", "both"], None), Ok(Provider::Codex), "the names bring their provider");
        assert_eq!(of(&["both"], None), Ok(Provider::Claude), "the caller's first");
        assert_eq!(of(&["c", "unknown"], None), Ok(Provider::Claude), "an unknown one is skipped later, with a reason");
        assert!(of(&["c", "x"], None).is_err());
        assert!(of(&["c"], Some(Provider::Codex)).is_err());
        assert_eq!(of(&["both", "x"], Some(Provider::Codex)), Ok(Provider::Codex));
    }
}
