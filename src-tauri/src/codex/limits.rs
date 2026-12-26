//! Rate limits of a ChatGPT subscription, the way Codex's own `/status` gets
//! them: `GET chatgpt.com/backend-api/wham/usage` with the access token from
//! `<CODEX_HOME>/auth.json`. Zero tokens. When the network or the token is
//! not there, the newer of Luna's last answer and the last `token_count` line
//! of a rollout (the same numbers as of the last turn) stands in.

use crate::http::{Agent, Error, Timeouts};
use crate::throttle::{self, now_ms};
use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
pub const RATE_429: &str = "rate-limited";
/// The server's 403, followed by `:` and the error it names, where known.
const REFUSED: &str = "usage refused (403)";
/// The network is not there (`http::Failure::offline`): not logged. Any other
/// failure without an answer is.
const OFFLINE: &str = "offline";

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct LimitWindow {
    /// `primary` | `secondary` | the metered feature of an additional limit.
    pub id: String,
    /// "5 hours", "week", or the limit's own name.
    pub label: String,
    /// 0..1
    pub used: f64,
    pub window_minutes: Option<i64>,
    /// ISO instant.
    pub resets_at: Option<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CodexLimits {
    /// `auth.json` holds ChatGPT tokens (`chatgpt_login`). The access token
    /// expiring is routine — Codex renews it from the refresh token on next use.
    pub signed_in: bool,
    pub email: Option<String>,
    pub plan: Option<String>,

    pub have_usage: bool,
    pub windows: Vec<LimitWindow>,

    /// `network` | `rollout`, and when the numbers were taken.
    pub source: Option<String>,
    pub fetched_at_ms: Option<f64>,

    /// The stored access token has expired; Codex refreshes it on next use.
    pub stale: bool,
    /// The usage endpoint throttled us; numbers above are the last known.
    pub rate_limited: Option<u64>,
    /// The usage endpoint refused (403) and has not answered since: any
    /// numbers above are old (`throttle::refusal_stands`).
    pub usage_refused: bool,
}

struct Auth {
    access: String,
    account_id: Option<String>,
    email: Option<String>,
    plan: Option<String>,
    expired: bool,
}

impl Auth {
    /// Who the login is: its ChatGPT account, else its email.
    fn who(&self) -> Option<String> {
        self.account_id.clone().or_else(|| self.email.clone())
    }
}

/// Codex rewrites `auth.json` in place (truncate + write, no rename), so a
/// reader can catch it half-written; a short retry rides that out.
fn read_auth_json(account_path: &str) -> Option<Value> {
    let path = Path::new(account_path).join("auth.json");
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        let Ok(text) = std::fs::read_to_string(&path) else { return None };
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            return Some(v);
        }
    }
    None
}

/// The claims of a JWT, unverified — this is our own token, read for the
/// email and plan it carries, not for trust.
pub(super) fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn plan_label(plan_type: &str) -> Option<String> {
    let p = match plan_type.trim() {
        "" | "unknown" => return None,
        "plus" => "Plus",
        "pro" => "Pro",
        "prolite" => "Pro Lite",
        "team" => "Team",
        "business" => "Business",
        "enterprise" => "Enterprise",
        "free" => "Free",
        "go" => "Go",
        "edu" => "Edu",
        other => return Some(other.replace('_', " ")),
    };
    Some(p.into())
}

/// Whether `auth.json` holds a ChatGPT login Codex can go on with: an access
/// token and the refresh token that renews it, neither blank, as `codex
/// doctor` judges a ChatGPT login ("ChatGPT auth is missing a refresh
/// token"). The exception is `auth_mode: "chatgptAuthTokens"`, tokens a host
/// application hands Codex, with an empty refresh token Codex never uses:
/// there the access token alone is the login. Codex 0.169.0 keeps those in
/// memory and writes no such `auth.json`, but its loader would take one, so
/// one found here is read the way Codex would read it.
pub(crate) fn chatgpt_login(auth: &Value) -> bool {
    let token = |key: &str| auth["tokens"][key].as_str().is_some_and(|t| !t.trim().is_empty());
    let external = auth["auth_mode"].as_str() == Some("chatgptAuthTokens");
    token("access_token") && (external || token("refresh_token"))
}

fn read_auth(account_path: &str) -> Option<Auth> {
    let v = read_auth_json(account_path)?;
    if !chatgpt_login(&v) {
        return None;
    }
    let tokens = &v["tokens"];
    let access = tokens["access_token"].as_str()?.to_string();
    let claims = tokens["id_token"].as_str().and_then(jwt_claims).unwrap_or(Value::Null);
    let auth_ns = &claims["https://api.openai.com/auth"];
    let expired = jwt_claims(&access).and_then(|c| c["exp"].as_u64()).map(|exp| now_ms() / 1000 >= exp).unwrap_or(false);
    Some(Auth {
        access,
        account_id: tokens["account_id"].as_str().or_else(|| auth_ns["chatgpt_account_id"].as_str()).map(str::to_owned),
        email: claims["email"].as_str().or_else(|| claims["https://api.openai.com/profile"]["email"].as_str()).map(str::to_owned),
        plan: auth_ns["chatgpt_plan_type"].as_str().and_then(plan_label),
        expired,
    })
}

/// A window's name from its length: "5 hours" and "week" for the two Codex
/// has had, any other length spelled out, so a new one is shown, not dropped.
pub fn window_label(minutes: Option<i64>) -> String {
    let count = |n: i64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    match minutes {
        Some(300) => "5 hours".into(),
        Some(10080) => "week".into(),
        Some(m) if m > 0 && m % 1440 == 0 => count(m / 1440, "day"),
        Some(m) if m > 0 && m % 60 == 0 => count(m / 60, "hour"),
        Some(m) if m > 0 => format!("{m} min"),
        _ => "limit".into(),
    }
}

/// Whether a window length other than the two Codex has had is yet to be
/// logged: once a run, as every poll brings it again.
fn length_is_news(minutes: Option<i64>) -> bool {
    static SAID: Mutex<BTreeSet<Option<i64>>> = Mutex::new(BTreeSet::new());
    !matches!(minutes, Some(300 | 10080)) && SAID.lock().unwrap_or_else(|e| e.into_inner()).insert(minutes)
}

fn note_length(minutes: Option<i64>) {
    if length_is_news(minutes) {
        let length = minutes.map_or("no stated length".to_string(), |m| format!("{m} min"));
        crate::log::info("codex-limits", &format!("a rate-limit window of {length}, new to Luna; shown as {:?}", window_label(minutes)));
    }
}

fn iso(secs: Option<i64>) -> Option<String> {
    let t = jiff::Timestamp::from_second(secs?).ok()?;
    Some(t.to_zoned_datetime(jiff::tz::TimeZone::UTC).strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// One window of the `wham/usage` response; none without its share, which
/// is no window at 0%.
fn window_from_api(id: &str, label: Option<&str>, w: &Value) -> Option<LimitWindow> {
    let used = w["used_percent"].as_f64()? / 100.0;
    let secs = w["limit_window_seconds"].as_i64();
    let minutes = secs.filter(|s| *s > 0).map(|s| (s + 59) / 60);
    note_length(minutes);
    Some(LimitWindow {
        id: id.into(),
        label: label.map(str::to_owned).unwrap_or_else(|| window_label(minutes)),
        used,
        window_minutes: minutes,
        resets_at: iso(w["reset_at"].as_i64()),
    })
}

/// Windows and plan out of a `wham/usage` response body.
pub fn windows_from_api(body: &Value) -> (Vec<LimitWindow>, Option<String>) {
    let mut out = vec![];
    let rl = &body["rate_limit"];
    out.extend(window_from_api("primary", None, &rl["primary_window"]));
    out.extend(window_from_api("secondary", None, &rl["secondary_window"]));
    if let Some(extra) = body["additional_rate_limits"].as_array() {
        for lim in extra {
            let feature = lim["metered_feature"].as_str().unwrap_or("extra");
            let name = lim["limit_name"].as_str().or_else(|| lim["normal_model_slug"].as_str()).unwrap_or(feature);
            let r = &lim["rate_limit"];
            if let Some(mut w) = window_from_api(feature, Some(name), &r["primary_window"]) {
                let wl = window_label(w.window_minutes);
                w.label = format!("{name} · {wl}");
                out.push(w);
            }
            if let Some(mut w) = window_from_api(&format!("{feature}:secondary"), Some(name), &r["secondary_window"]) {
                let wl = window_label(w.window_minutes);
                w.label = format!("{name} · {wl}");
                out.push(w);
            }
        }
    }
    (out, body["plan_type"].as_str().and_then(plan_label))
}

/// Windows and plan out of a rollout's `rate_limits` snapshot.
pub fn windows_from_rollout(snapshot: &Value) -> (Vec<LimitWindow>, Option<String>) {
    let mut out = vec![];
    for (id, key) in [("primary", "primary"), ("secondary", "secondary")] {
        let w = &snapshot[key];
        let Some(used) = w["used_percent"].as_f64() else { continue };
        let minutes = w["window_minutes"].as_i64();
        note_length(minutes);
        out.push(LimitWindow {
            id: id.into(),
            label: window_label(minutes),
            used: used / 100.0,
            window_minutes: minutes,
            resets_at: iso(w["resets_at"].as_i64()),
        });
    }
    (out, snapshot["plan_type"].as_str().and_then(plan_label))
}

fn get_usage(url: &str, auth: &Auth) -> Result<Value, String> {
    // The read timeout is per read and the connect one per address, so only
    // the overall one bounds the request as a whole.
    let t = Timeouts { connect: Duration::from_secs(5), read: Duration::from_secs(10), total: Some(Duration::from_secs(15)) };
    let mut req = Agent::new(t)?
        .get(url)
        .header("Authorization", &format!("Bearer {}", auth.access))
        .header("User-Agent", "codex_cli_rs")
        .header("originator", "codex_cli_rs")
        .header("Accept", "application/json");
    if let Some(id) = &auth.account_id {
        req = req.header("ChatGPT-Account-Id", id);
    }
    let resp = req.call().map_err(|e| match e {
        Error::Status(401, ..) => "token expired — run a session to refresh".to_string(),
        Error::Status(403, _, r) => format!("{REFUSED}:{}", r.error_code().unwrap_or_default()),
        Error::Status(429, _, r) => {
            format!("{RATE_429}:{}", r.header("retry-after").and_then(|h| h.trim().parse::<u64>().ok()).unwrap_or(0))
        }
        Error::Transport(t) if t.offline => format!("{OFFLINE}: {t}"),
        other => other.to_string(),
    })?;
    resp.json()
}

/// How long Luna's own last answer from the endpoint stands in for a new one,
/// as for Claude (claude/limits.rs `NETWORK_EVERY_MS`): the window asks every
/// minute, and each ask went to the network. Idle numbers barely move, a
/// turn's own snapshot in its rollout is taken when newer, and a click on
/// refresh (`force`) still asks right away.
const NETWORK_EVERY_MS: u64 = 10 * 60 * 1000;

/// Whether a fetch at `now` goes to the endpoint, given when its last answer
/// for the account came (`answered_at`).
fn asks_now(answered_at: Option<u64>, now: u64, force: bool) -> bool {
    force || answered_at.is_none_or(|at| now.saturating_sub(at) >= NETWORK_EVERY_MS)
}

/// The last answer from the endpoint, per account path, when it came, and
/// for whom (`Auth::who`): a folder deleted and made again, signed in as
/// someone else, neither gets the last one's numbers nor waits out their
/// ten minutes.
type LastAnswers = HashMap<String, (u64, Value, Option<String>)>;

fn last_answer() -> &'static Mutex<LastAnswers> {
    static LAST: OnceLock<Mutex<LastAnswers>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The last answer for `account_path`, if it was taken for `who`: a login
/// not known on either side matches none.
fn last_for(account_path: &str, who: Option<&str>) -> Option<(u64, Value)> {
    let m = last_answer().lock().ok()?;
    m.get(account_path).filter(|(_, _, w)| w.is_some() && w.as_deref() == who).map(|(at, v, _)| (*at, v.clone()))
}

/// What is known without asking the endpoint: Luna's own last answer from it,
/// or the newest rollout's snapshot, whichever was taken later. Each is the
/// whole picture, so the older would bring back a window the newer one no
/// longer has. A snapshot with no window in it says nothing.
fn from_newest_known(out: &mut CodexLimits, account_path: &str, who: Option<&str>) {
    let remembered = last_for(account_path, who);
    let rollout = super::session::latest_rate_limits(account_path).and_then(|(snapshot, ts)| {
        let (windows, plan) = windows_from_rollout(&snapshot);
        let at = ts.parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond().max(0) as u64);
        (!windows.is_empty()).then_some((at, windows, plan))
    });
    let rollout = match (remembered, rollout) {
        (Some((said_at, _)), Some(r @ (Some(at), _, _))) if at > said_at => r,
        (Some((said_at, body)), _) => return from_answer(out, &body, said_at),
        (None, Some(r)) => r,
        (None, None) => return,
    };
    let (at, windows, plan) = rollout;
    out.windows = windows;
    out.have_usage = true;
    out.source = Some("rollout".into());
    out.fetched_at_ms = at.map(|at| at as f64);
    if out.plan.is_none() {
        out.plan = plan;
    }
}

/// A `wham/usage` answer, taken at `at`, into the DTO. One that carries its
/// `rate_limit` is the whole picture even with no window in it: the windows
/// it lacks are gone, so it is usage known (none), not a round that brought
/// nothing, through which the UI keeps the last numbers it had.
fn from_answer(out: &mut CodexLimits, body: &Value, at: u64) {
    let (windows, plan) = windows_from_api(body);
    if plan.is_some() {
        out.plan = plan;
    }
    out.windows = windows;
    out.have_usage = !out.windows.is_empty() || body["rate_limit"].is_object();
    out.source = Some("network".into());
    out.fetched_at_ms = Some(at as f64);
}

pub(crate) fn fetch_limits(account_path: &str, force: bool) -> Result<CodexLimits, String> {
    fetch_limits_from(USAGE_URL, account_path, force)
}

/// `fetch_limits`, of the endpoint at `url`.
fn fetch_limits_from(url: &str, account_path: &str, force: bool) -> Result<CodexLimits, String> {
    let mut out = fetch_limits_read(url, account_path, force)?;
    out.usage_refused =
        login_now(account_path).is_some_and(|login| throttle::refusal_stands(account_path, login, out.fetched_at_ms, NETWORK_EVERY_MS));
    Ok(out)
}

/// The credentials the folder holds now, as the holds tell them apart.
fn login_now(account_path: &str) -> Option<throttle::Login> {
    read_auth(account_path).map(|auth| throttle::Login::of(&auth.access))
}

fn fetch_limits_read(url: &str, account_path: &str, force: bool) -> Result<CodexLimits, String> {
    let mut out = CodexLimits::default();
    let Some(auth) = read_auth(account_path) else {
        return Ok(out);
    };
    out.signed_in = true;
    let who = auth.who();
    out.email = auth.email.clone();
    out.plan = auth.plan.clone();

    if auth.expired {
        out.stale = true;
        from_newest_known(&mut out, account_path, who.as_deref());
        return Ok(out);
    }

    let answered_at = last_for(account_path, who.as_deref()).map(|(at, _)| at);
    if !asks_now(answered_at, now_ms(), force) {
        from_newest_known(&mut out, account_path, who.as_deref());
        return Ok(out);
    }

    if let Some(secs) = throttle::remaining(account_path).filter(|_| !force) {
        out.rate_limited = Some(secs);
        from_newest_known(&mut out, account_path, who.as_deref());
        return Ok(out);
    }

    let login = throttle::Login::of(&auth.access);
    if !force && throttle::refusal_holds(account_path, login) {
        from_newest_known(&mut out, account_path, who.as_deref());
        return Ok(out);
    }

    if !crate::token_use::allowed("Codex usage limits", account_path) {
        from_newest_known(&mut out, account_path, who.as_deref());
        return Ok(out);
    }

    match get_usage(url, &auth) {
        Ok(body) => {
            let at = now_ms();
            from_answer(&mut out, &body, at);
            throttle::answered(account_path, login, || login_now(account_path));
            // One without its rate limits says nothing to fall back on.
            if out.have_usage {
                if let Ok(mut m) = last_answer().lock() {
                    m.insert(account_path.to_string(), (at, body, who.clone()));
                }
            }
        }
        Err(e) if e.starts_with(RATE_429) => {
            let secs: u64 = e.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            out.rate_limited = Some(throttle::hit("codex-limits", account_path, secs));
            from_newest_known(&mut out, account_path, who.as_deref());
        }
        Err(e) if e.starts_with(REFUSED) => {
            let code = e.rsplit(':').next().filter(|code| !code.is_empty());
            throttle::refused("codex-limits", account_path, login, code, || login_now(account_path));
            from_newest_known(&mut out, account_path, who.as_deref());
        }
        // Every account fails at once until the network is back.
        Err(e) if e.starts_with(OFFLINE) => from_newest_known(&mut out, account_path, who.as_deref()),
        Err(e) => {
            crate::log::warn("codex-limits", &format!("usage failed for {account_path}: {e}"));
            from_newest_known(&mut out, account_path, who.as_deref());
            if !out.have_usage {
                return Err(e);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_usage_response() {
        let body: Value = serde_json::from_str(
            r#"{"plan_type":"plus",
                "rate_limit":{"allowed":true,"limit_reached":false,
                  "primary_window":{"used_percent":37,"limit_window_seconds":604800,"reset_after_seconds":1000,"reset_at":1789000000},
                  "secondary_window":null},
                "additional_rate_limits":[{"limit_name":"GPT-5 Codex Spark","metered_feature":"codex_spark",
                  "rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":18000,"reset_at":1789001000}}}]}"#,
        )
        .unwrap();
        let (w, plan) = windows_from_api(&body);
        assert_eq!(plan.as_deref(), Some("Plus"));
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].id, "primary");
        assert_eq!(w[0].label, "week");
        assert!((w[0].used - 0.37).abs() < 1e-9);
        assert_eq!(w[0].window_minutes, Some(10080));
        assert!(w[0].resets_at.as_deref().unwrap().starts_with("2026-"));
        assert_eq!(w[1].id, "codex_spark");
        assert_eq!(w[1].label, "GPT-5 Codex Spark · 5 hours");
    }

    #[test]
    fn maps_a_rollout_snapshot() {
        let snap: Value = serde_json::from_str(
            r#"{"primary":{"used_percent":12.5,"window_minutes":300,"resets_at":1789000000},"secondary":{"used_percent":40,"window_minutes":10080,"resets_at":null},"plan_type":"pro"}"#,
        )
        .unwrap();
        let (w, plan) = windows_from_rollout(&snap);
        assert_eq!(plan.as_deref(), Some("Pro"));
        assert_eq!(w[0].label, "5 hours");
        assert_eq!(w[1].label, "week");
        assert_eq!(w[1].resets_at, None);
    }

    #[test]
    fn decodes_jwt_claims() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"email":"a@b.c","exp":1700000000,"https://api.openai.com/auth":{"chatgpt_plan_type":"plus"}}"#);
        let token = format!("hdr.{payload}.sig");
        let c = jwt_claims(&token).unwrap();
        assert_eq!(c["email"], "a@b.c");
        assert_eq!(c["https://api.openai.com/auth"]["chatgpt_plan_type"], "plus");
        assert!(jwt_claims("nonsense").is_none());
    }

    #[test]
    fn labels_windows() {
        assert_eq!(window_label(Some(300)), "5 hours");
        assert_eq!(window_label(Some(10080)), "week");
        assert_eq!(window_label(Some(2880)), "2 days");
        assert_eq!(window_label(Some(1440)), "1 day");
        assert_eq!(window_label(Some(60)), "1 hour");
        assert_eq!(window_label(Some(90)), "90 min");
        assert_eq!(window_label(None), "limit");
    }

    /// The answer as the endpoint gave it on 2026-11-09: the week alone.
    #[test]
    fn a_window_the_answer_lacks_is_absent_not_zero() {
        let body: Value = serde_json::from_str(
            r#"{"plan_type":"plus",
                "rate_limit":{"allowed":true,"limit_reached":false,
                  "primary_window":{"used_percent":37,"limit_window_seconds":604800,"reset_after_seconds":1000,"reset_at":1789000000},
                  "secondary_window":null}}"#,
        )
        .unwrap();
        let (w, _) = windows_from_api(&body);
        assert_eq!(w.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["week"]);

        // A window without its share is no window either.
        let body = serde_json::json!({ "rate_limit": {
            "primary_window": { "limit_window_seconds": 18000, "reset_at": 1789000000 },
            "secondary_window": { "used_percent": 40, "limit_window_seconds": 604800, "reset_at": 1789000000 } } });
        assert_eq!(windows_from_api(&body).0.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["secondary"]);
        let snap =
            serde_json::json!({ "primary": { "window_minutes": 300 }, "secondary": { "used_percent": 40, "window_minutes": 10080 } });
        assert_eq!(windows_from_rollout(&snap).0.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["week"]);
    }

    #[test]
    fn a_window_of_a_new_length_is_kept_under_its_length() {
        let body: Value = serde_json::from_str(
            r#"{"rate_limit":{
                  "primary_window":{"used_percent":12,"limit_window_seconds":86400,"reset_at":1789000000},
                  "secondary_window":{"used_percent":64,"limit_window_seconds":2592000,"reset_at":1790000000}},
                "additional_rate_limits":[{"limit_name":"GPT-5 Codex Spark","metered_feature":"codex_spark",
                  "rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":7200,"reset_at":1789001000}}}]}"#,
        )
        .unwrap();
        let (w, _) = windows_from_api(&body);
        let rows: Vec<(&str, &str, f64, Option<i64>)> =
            w.iter().map(|w| (w.id.as_str(), w.label.as_str(), w.used, w.window_minutes)).collect();
        assert_eq!(
            rows,
            [
                ("primary", "1 day", 0.12, Some(1440)),
                ("secondary", "30 days", 0.64, Some(43200)),
                ("codex_spark", "GPT-5 Codex Spark · 2 hours", 0.05, Some(120)),
            ]
        );
        let snap = serde_json::json!({ "primary": { "used_percent": 3, "window_minutes": 1440, "resets_at": 1789000000 } });
        assert_eq!(windows_from_rollout(&snap).0[0].label, "1 day");
    }

    /// An answer whose rate limits hold no window is usage known, none of it:
    /// the UI keeps its last numbers only through a round that brought nothing.
    #[test]
    fn an_answer_with_no_window_left_is_usage_known_not_nothing() {
        let mut out = CodexLimits::default();
        let week = serde_json::json!({ "rate_limit": {
            "primary_window": { "used_percent": 96, "limit_window_seconds": 604800, "reset_at": 1789000000 } } });
        from_answer(&mut out, &week, 1);
        assert_eq!((out.have_usage, out.windows.len()), (true, 1));

        for empty in [
            serde_json::json!({ "rate_limit": { "primary_window": null, "secondary_window": null } }),
            serde_json::json!({ "rate_limit": { "primary_window": { "limit_window_seconds": 604800 } } }),
        ] {
            from_answer(&mut out, &empty, 2);
            assert_eq!((out.have_usage, out.windows.len(), out.fetched_at_ms), (true, 0, Some(2.0)), "{empty}");
        }

        // A body without its rate limits says nothing about the windows.
        from_answer(&mut out, &serde_json::json!({ "plan_type": "plus" }), 3);
        assert!(!out.have_usage);
    }

    /// An account folder with an access token long expired, so that a fetch
    /// falls back at once and asks nothing, and one rollout written `ago` ms
    /// before now, with a 5-hour window at 40% and the week at 96%.
    fn account_with_rollout(tag: &str, ago: u64) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("luna-codex-limits-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"exp":1}"#);
        let today = jiff::ZonedDateTime::now();
        let day = dir.join("sessions").join(today.strftime("%Y/%m/%d").to_string());
        std::fs::create_dir_all(&day).unwrap();
        let auth =
            serde_json::json!({ "tokens": { "access_token": format!("hdr.{claims}.sig"), "refresh_token": "rt", "account_id": "acc" } });
        std::fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
        let at = jiff::Timestamp::from_millisecond((now_ms() - ago) as i64).unwrap().to_string();
        let line = serde_json::json!({ "timestamp": at, "type": "event_msg", "payload": { "type": "token_count", "info": null, "rate_limits": {
            "primary": { "used_percent": 40, "window_minutes": 300, "resets_at": null },
            "secondary": { "used_percent": 96, "window_minutes": 10080, "resets_at": null } } } });
        let name = format!("rollout-{}-limits-test.jsonl", today.strftime("%Y-%m-%dT%H-%M-%S"));
        std::fs::write(day.join(name), format!("{line}\n")).unwrap();
        let path = dir.to_string_lossy().into_owned();
        (dir, path)
    }

    #[test]
    fn an_older_rollout_does_not_bring_back_a_window_a_newer_answer_lacks() {
        let week_only = serde_json::json!({ "rate_limit": {
            "primary_window": { "used_percent": 41, "limit_window_seconds": 604800, "reset_at": 1789000000 }, "secondary_window": null } });
        let labels = |out: &CodexLimits| out.windows.iter().map(|w| w.label.clone()).collect::<Vec<_>>();

        // The rollout a minute old; the endpoint's answer since has the week
        // alone. The next fetch that cannot ask:
        let (dir, path) = account_with_rollout("newer-answer", 60_000);
        last_answer().lock().unwrap().insert(path.clone(), (now_ms() - 10_000, week_only.clone(), Some("acc".into())));
        let out = fetch_limits(&path, false).unwrap();
        assert!(out.stale, "fell back, asked nothing");
        assert_eq!((labels(&out), out.source.as_deref()), (vec!["week".to_string()], Some("network")));
        last_answer().lock().unwrap().remove(&path);
        let _ = std::fs::remove_dir_all(&dir);

        // The other way round the rollout is the newer, and stands.
        let (dir, path) = account_with_rollout("newer-rollout", 10_000);
        last_answer().lock().unwrap().insert(path.clone(), (now_ms() - 60_000, week_only, Some("acc".into())));
        let out = fetch_limits(&path, false).unwrap();
        assert_eq!((labels(&out), out.source.as_deref()), (vec!["5 hours".to_string(), "week".to_string()], Some("rollout")));
        last_answer().lock().unwrap().remove(&path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One request per account per `NETWORK_EVERY_MS`, a refresh aside.
    #[test]
    fn the_endpoint_is_asked_once_in_ten_minutes_unless_forced() {
        let now = 100 * NETWORK_EVERY_MS;
        assert!(asks_now(None, now, false), "never asked");
        assert!(!asks_now(Some(now - 60_000), now, false), "a minute old stands");
        assert!(!asks_now(Some(now - NETWORK_EVERY_MS + 1), now, false));
        assert!(asks_now(Some(now - NETWORK_EVERY_MS), now, false), "ten minutes old is asked again");
        assert!(asks_now(Some(now - 60_000), now, true), "a refresh asks");
        // A clock set back leaves the answer standing, not asked every poll.
        assert!(!asks_now(Some(now + 60_000), now, false));
    }

    /// A poll inside the ten minutes is served what the last answer said,
    /// as fresh as it was, with a token still good: nothing is stale.
    #[test]
    fn a_poll_inside_the_ten_minutes_is_served_the_last_answer() {
        let dir = std::env::temp_dir().join(format!("luna-codex-limits-cached-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, now_ms() / 1000 + 3600));
        let auth =
            serde_json::json!({ "tokens": { "access_token": format!("hdr.{claims}.sig"), "refresh_token": "rt", "account_id": "acc" } });
        std::fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
        let path = dir.to_string_lossy().into_owned();
        let body = serde_json::json!({ "rate_limit": {
            "primary_window": { "used_percent": 12, "limit_window_seconds": 18000, "reset_at": 1789000000 }, "secondary_window": null } });
        let at = now_ms() - 60_000;
        last_answer().lock().unwrap().insert(path.clone(), (at, body.clone(), Some("someone else".into())));
        assert!(last_for(&path, Some("acc")).is_none(), "another login's answer is none of this one's");
        assert!(last_for(&path, None).is_none(), "a login not known matches none");
        last_answer().lock().unwrap().insert(path.clone(), (at, body.clone(), None));
        assert!(last_for(&path, None).is_none(), "nor does one taken for no known login");
        last_answer().lock().unwrap().insert(path.clone(), (at, body, Some("acc".into())));
        let out = fetch_limits(&path, false).unwrap();
        assert!(out.signed_in && !out.stale && out.rate_limited.is_none());
        assert_eq!((out.source.as_deref(), out.fetched_at_ms), (Some("network"), Some(at as f64)));
        assert_eq!(out.windows.iter().map(|w| (w.label.as_str(), (w.used * 100.0).round())).collect::<Vec<_>>(), vec![("5 hours", 12.0)]);
        last_answer().lock().unwrap().remove(&path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 403 holds the account as for Claude; a request that reaches no
    /// server is no error of the account's.
    #[test]
    fn a_refused_account_is_held_until_a_new_sign_in_and_no_network_is_no_failure() {
        let dir = std::env::temp_dir().join(format!("luna-codex-limits-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, now_ms() / 1000 + 3600));
        // A sign-in of the same account each time, with a token of its own.
        let sign_in = |token: &str| {
            let access = format!("hdr.{claims}.{token}");
            let auth = serde_json::json!({ "tokens": { "access_token": access, "refresh_token": "rt", "account_id": "acc" } });
            std::fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
        };
        sign_in("first");
        let path = dir.to_string_lossy().into_owned();

        // A port nothing listens on: bound, then let go.
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let out = fetch_limits_from(&format!("http://{gone}/"), &path, false).unwrap();
        assert!(!out.have_usage && !out.usage_refused);
        // A connection cut before an answer is no missing network: with no
        // figures to show, it is an error.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cut = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = std::io::Read::read(&mut conn, &mut [0u8; 4096]);
        });
        assert!(fetch_limits_from(&cut, &path, false).is_err());

        let week = r#"{"rate_limit":{"primary_window":{"used_percent":5,"limit_window_seconds":604800,"reset_at":1789000000}}}"#;
        let no = ("403 Forbidden", "<html>no</html>");
        let (url, asked) = crate::http::answering(vec![no, no, ("200 OK", week)]);
        for _ in 0..3 {
            let out = fetch_limits_from(&url, &path, false).unwrap();
            assert!(out.signed_in && out.usage_refused && !out.have_usage);
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "held after the first");
        sign_in("second");
        for _ in 0..2 {
            assert!(fetch_limits_from(&url, &path, false).unwrap().usage_refused);
        }
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2, "a new sign-in is asked, and held in turn");
        let out = fetch_limits_from(&url, &path, true).unwrap();
        assert_eq!((out.usage_refused, out.windows.len()), (false, 1), "a Refresh asks at once");
        last_answer().lock().unwrap().remove(&path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Blank tokens are no login: the panel offers a sign-in, not a
    /// stale row, and a helper is not sent there.
    #[test]
    fn a_blank_or_missing_token_is_no_chatgpt_login() {
        use serde_json::json;
        assert!(chatgpt_login(&json!({ "tokens": { "access_token": "at", "refresh_token": "rt", "id_token": "it" } })));
        assert!(!chatgpt_login(&json!({ "tokens": { "access_token": "", "refresh_token": "", "id_token": "" } })));
        assert!(!chatgpt_login(&json!({ "tokens": { "access_token": "at", "refresh_token": " " } })));
        assert!(!chatgpt_login(&json!({ "tokens": { "access_token": "\t", "refresh_token": "rt" } })));
        assert!(!chatgpt_login(&json!({ "tokens": { "access_token": "at" } })));
        assert!(!chatgpt_login(&json!({ "tokens": null, "OPENAI_API_KEY": "sk-1" })), "a key is no ChatGPT login");

        let dir = std::env::temp_dir().join(format!("luna-codex-limits-blank-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("auth.json"), r#"{"tokens":{"access_token":"","refresh_token":"","id_token":""}}"#).unwrap();
        let out = fetch_limits(&dir.to_string_lossy(), true).unwrap();
        assert!(!out.signed_in && !out.stale);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tokens a host application supplied (`auth_mode: "chatgptAuthTokens"`)
    /// come with an empty refresh token, as Codex 0.169.0 builds them (in
    /// memory; this `auth.json` is what its loader would take): the access
    /// token alone is the login there, and only there.
    #[test]
    fn supplied_tokens_need_no_refresh_token() {
        use serde_json::json;
        let supplied = |access: &str| json!({ "auth_mode": "chatgptAuthTokens", "tokens": { "access_token": access, "refresh_token": "", "account_id": "acc" } });
        assert!(chatgpt_login(&supplied("at")));
        assert!(!chatgpt_login(&supplied(" ")), "a blank access token is no login in any mode");
        assert!(!chatgpt_login(&json!({ "auth_mode": "chatgpt", "tokens": { "access_token": "at", "refresh_token": "" } })));
        assert!(chatgpt_login(&json!({ "auth_mode": "chatgpt", "tokens": { "access_token": "at", "refresh_token": "rt" } })));

        let dir = std::env::temp_dir().join(format!("luna-codex-limits-supplied-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("auth.json"), supplied("hdr.e30.sig").to_string()).unwrap();
        let auth = read_auth(&dir.to_string_lossy()).expect("signed in");
        assert_eq!(auth.account_id.as_deref(), Some("acc"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_window_length_is_logged_once() {
        assert!(!length_is_news(Some(300)) && !length_is_news(Some(10080)), "the two Codex has had");
        assert!(length_is_news(Some(4321)));
        assert!(!length_is_news(Some(4321)), "every poll brings it again");
    }
}
